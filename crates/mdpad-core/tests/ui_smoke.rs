//! Headless end-to-end tests for the GPUI half of the kernel.
//!
//! Lives outside `src/` on purpose: a `#[test]` inside the kernel crate makes
//! rustc expand attribute macros for minutes.
//!
//! `#[gpui::test]` runs the body on GPUI's test platform, a purely in-process
//! fake: no X11/Wayland connection, no GPU, no window manager. Text is shaped
//! by `NoopTextSystem`, so geometry is real but glyphs have no width — enough
//! to exercise focus, input, commands and file writes, not painting.
//!
//! `MdPad::new` restores `Draft::load()` from `XDG_DATA_HOME`, and every
//! keystroke saves the draft back there: both are process-global, while cargo's
//! harness runs test bodies on parallel threads of one process. [`ENV_LOCK`]
//! serialises the flows and [`Sandbox`] gives each one its own config and data
//! dirs, so the tests below can be independent without touching the
//! developer's real `~/.config/mdpad` or `~/.local/share/mdpad`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use gpui::{
    px, rgba, size, AnyWindowHandle, AppContext, Entity, Keystroke, Modifiers, TestAppContext,
    VisualTestContext,
};
use gpui_kit::component::theme::Theme;

use mdpad_core::app::{DialogKind, Save, VimMode};
use mdpad_core::config::Config;
use mdpad_core::layout_spec::{self, node_radius, Node};
use mdpad_core::store::Draft;
use mdpad_core::theme::{self, ThemeKind, ThemeOverrides, Tokens};
use mdpad_core::MdPad;

/// Serialises the whole test body, not just the env setup: the draft is read
/// in `MdPad::new` and written on every document change, so a second flow
/// running concurrently would see the first one's `XDG_DATA_HOME`.
///
/// A poisoned lock is ignored on purpose — one failing test must not turn
/// every later test into a panic about the mutex.
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Scratch `XDG_CONFIG_HOME`/`XDG_DATA_HOME` for one test, torn down on drop.
struct Sandbox {
    root: PathBuf,
    saved_config: Option<OsString>,
    saved_data: Option<OsString>,
    // Declared last so the lock is released only after the env is restored.
    _lock: MutexGuard<'static, ()>,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        let lock = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // The pid keeps parallel test *binaries* (`cargo test --workspace`
        // runs several processes) from sharing a directory.
        let parent = std::env::temp_dir();
        let own = format!("mdpad-ui-{name}-");
        // The app flushes a still-pending draft when the test's app context
        // shuts down, and that happens after this struct's `Drop` has removed
        // the root: the exit write recreates `data/mdpad/draft.json`. Drop this
        // test's leftovers from earlier runs so they cannot pile up.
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

    /// Write a note inside the sandbox and return its path.
    fn seed_note(&self, name: &str, text: &str) -> PathBuf {
        let path = self.root.join(name);
        std::fs::write(&path, text).expect("seed note");
        path
    }

    /// Make `root` the vault through the draft, which `MdPad::new` restores.
    ///
    /// Without a vault the sidebar renders its "Настройки" placeholder instead
    /// of a tree, so a layout test that needs a sidebar row has to seed this
    /// the same way a previous session would have left it.
    fn seed_vault(&self, root: &Path, note: &Path) {
        let draft = Draft {
            name: note
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: Some(note.to_string_lossy().into_owned()),
            vault: Some(root.to_string_lossy().into_owned()),
            content: std::fs::read_to_string(note).unwrap_or_default(),
            sidebar_open: true,
            ..Draft::default()
        };
        let path = mdpad_core::store::draft_path();
        std::fs::create_dir_all(path.parent().expect("draft dir")).expect("draft dir");
        std::fs::write(&path, draft.to_json().expect("draft json")).expect("seed draft");
    }

    /// Write a `layout.json` (the same file the HUD preset installs) before the
    /// app boots: `ConfigReload::new` reads it once, so it has to be on disk
    /// before `open_app`.
    fn seed_layout(&self, json: &str) {
        let path = mdpad_core::layout_spec::layout_path();
        std::fs::create_dir_all(path.parent().expect("layout dir")).expect("layout dir");
        std::fs::write(&path, json).expect("seed layout");
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        restore("XDG_CONFIG_HOME", &self.saved_config);
        restore("XDG_DATA_HOME", &self.saved_data);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn restore(name: &str, saved: &Option<OsString>) {
    match saved {
        Some(value) => std::env::set_var(name, value),
        None => std::env::remove_var(name),
    }
}

fn open_app(cx: &mut TestAppContext, config: Config) -> (AnyWindowHandle, Entity<MdPad>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(cx, ThemeKind::Light, &config.ui, &ThemeOverrides::default());
    });
    let handle = cx.add_window(|window, cx| {
        MdPad::new(
            window,
            cx,
            config,
            ThemeOverrides::default(),
            mdpad_modules::build,
            mdpad_modules::available_modules(),
        )
    });
    let app = handle.root(cx).expect("root view");
    (handle.into(), app)
}

/// Draws one frame so the element tree, focus path and action handlers exist.
fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .expect("draw a frame");
    cx.run_until_parked();
}

/// Sends one character the way GPUI's platform does: a keystroke carrying it.
fn type_text(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    let os = cx.read(|cx| cx.platform_info().os);
    for character in text.chars() {
        let text = character.to_string();
        let mut keystroke = Keystroke::parse_with_os(&text, os).expect("a char is a keystroke");
        keystroke.key_char = Some(text);
        cx.dispatch_keystroke(window, keystroke);
    }
    cx.run_until_parked();
}

/// Sends a named key (`escape`, `enter`, `ctrl-r`, or a single character that
/// needs no `key_char`) using the platform's key layout.
fn press(cx: &mut TestAppContext, window: AnyWindowHandle, name: &str) {
    let os = cx.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(name, os).expect("a named keystroke parses");
    cx.dispatch_keystroke(window, keystroke);
    cx.run_until_parked();
}

fn text_of(app: &Entity<MdPad>, cx: &TestAppContext) -> String {
    cx.read(|cx| app.read(cx).content().to_owned())
}

/// Offset of the Vim block caret; `None` in Insert mode, where the editor's
/// own caret is authoritative.
fn vim_caret(app: &Entity<MdPad>, cx: &TestAppContext) -> Option<usize> {
    cx.read(|cx| app.read(cx).vim_caret_offset(cx))
}

fn vim_mode(app: &Entity<MdPad>, cx: &TestAppContext) -> VimMode {
    cx.read(|cx| app.read(cx).vim_mode())
}

fn command_line(app: &Entity<MdPad>, cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| app.read(cx).vim_command_line())
}

/// Mount the app, open `note`, and focus the text area — the state every flow
/// below starts from.
fn open_focused(
    cx: &mut TestAppContext,
    config: Config,
    note: &Path,
) -> (AnyWindowHandle, Entity<MdPad>) {
    let (window, app) = open_app(cx, config);
    frame(cx, window);
    // Guards the two-list pitfall: every module the default config enables
    // must exist in `mdpad_modules::available()`, and every slot/status item
    // the defaults name must resolve.
    let warnings: Vec<String> = cx.read(|cx| app.read(cx).warnings().to_vec());
    assert!(
        warnings.is_empty(),
        "default config does not resolve against the shipped modules: {warnings:?}"
    );
    cx.update_window(window, |_, window, cx| {
        app.update(cx, |app, cx| app.open_note(note.to_path_buf(), window, cx));
    })
    .expect("open the note");
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        app.update(cx, |app, cx| app.focus_editor(window, cx));
    })
    .expect("focus the editor");
    frame(cx, window);
    (window, app)
}

/// Open a note, type one character, save through the real `Save` command, and
/// check the file on disk: the whole path the unit tests cannot reach (draft
/// load, focus, `InputEvent::Change`, `fsx::write_atomic`).
#[gpui::test]
fn typing_then_save_writes_the_note(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("save");
    assert!(
        Draft::load().is_none(),
        "the scratch data dir must start without a draft"
    );

    let original = "# Title\n\nbody\n";
    let note = sandbox.seed_note("note.md", original);
    let (window, app) = open_focused(cx, Config::default(), &note);

    assert_eq!(text_of(&app, cx), original, "the note is in the buffer");
    assert!(
        !cx.read(|cx| app.read(cx).is_dirty()),
        "a freshly opened note is clean"
    );

    type_text(cx, window, "z");
    frame(cx, window);

    let typed = text_of(&app, cx);
    assert_ne!(typed, original, "typing must reach the document");
    assert!(typed.contains('z'), "the typed character is in {typed:?}");
    assert!(
        cx.read(|cx| app.read(cx).is_dirty()),
        "typing must mark the document dirty"
    );
    // Opening the note wrote the draft, so this keystroke falls inside the
    // write interval: the gate holds it and the trailing timer flushes it.
    // The gate reads the real clock, the timer reads GPUI's test clock, so
    // move both: sleep past the interval, then run the expiring timer.
    std::thread::sleep(Duration::from_millis(300));
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    let draft = Draft::load().expect("a normal edit leaves a draft on disk");
    assert!(
        draft.content.contains('z'),
        "the draft holds the typed text: {:?}",
        draft.content
    );

    cx.dispatch_action(window, Save);

    assert_eq!(
        std::fs::read_to_string(&note).expect("note still exists"),
        typed,
        "Save writes the buffer to the open note"
    );
    assert!(
        !cx.read(|cx| app.read(cx).is_dirty()),
        "Save clears the dirty flag"
    );
}

/// A burst of keystrokes must leave the *newest* text in `draft.json`.
///
/// The first change is due (nothing has been written yet), so it starts one
/// background write; the rest of the burst replaces the writer's pending draft
/// while that write is still queued on the test executor, because
/// `dispatch_keystroke` does not drain the executor and no timer can fire (the
/// gate reads the real clock, this test advances no fake one). `run_until_parked`
/// then runs the write once — and it has to put the last keystroke's text on
/// disk, not the first one's.
///
/// What this harness cannot show: that the write runs on a different thread.
/// GPUI's test scheduler runs background tasks on the test thread, so this
/// proves the hand-off ordering, not the thread it ends up on.
#[gpui::test]
fn a_keystroke_burst_leaves_the_newest_text_in_the_draft(cx: &mut TestAppContext) {
    let _sandbox = Sandbox::new("draft-burst");
    assert!(Draft::load().is_none(), "no draft in the scratch data dir");

    let (window, app) = open_app(cx, Config::default());
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        app.update(cx, |app, cx| app.focus_editor(window, cx));
    })
    .expect("focus the editor");
    frame(cx, window);
    assert!(
        Draft::load().is_none(),
        "mounting and drawing a window writes no draft, so the first change is due"
    );

    type_text(cx, window, "abcdefghij");

    let newest = text_of(&app, cx);
    assert!(
        newest.contains("abcdefghij"),
        "the burst reached the buffer: {newest:?}"
    );
    let draft = Draft::load().expect("the burst leaves a draft on disk");
    assert_eq!(
        draft.content, newest,
        "the draft holds the newest text, not the keystroke that started the write"
    );
}

/// `i` → real keystrokes → `Esc` must leave the insertion in the buffer, `u`
/// must take it back together with the cursor, and `Ctrl-R` must put it back.
///
/// This covers the undo/redo stacks through what the pure tests skip: the text
/// input's own `InputEvent::Change`, the caret sync in `vim_cursor` /
/// `set_vim_cursor`, and the key capture in the editor module.
#[gpui::test]
fn vim_insert_undo_redo_round_trip(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("vim-undo");
    assert!(Draft::load().is_none(), "no draft in the scratch data dir");

    let original = "one\ntwo\n";
    let note = sandbox.seed_note("note.md", original);
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);

    assert!(cx.read(|cx| app.read(cx).vim_enabled()), "Vim is on");
    assert_eq!(
        vim_mode(&app, cx),
        VimMode::Normal,
        "a note opens in Normal"
    );
    assert_eq!(
        vim_caret(&app, cx),
        Some(0),
        "the block caret starts on the first character"
    );

    press(cx, window, "i");
    frame(cx, window);
    assert_eq!(vim_mode(&app, cx), VimMode::Insert, "`i` enters Insert");
    assert_eq!(
        vim_caret(&app, cx),
        None,
        "Insert mode uses the text input's caret, not the block caret"
    );

    type_text(cx, window, "X");
    frame(cx, window);
    assert_eq!(
        text_of(&app, cx),
        "Xone\ntwo\n",
        "typed characters reach the buffer through the editor element"
    );

    press(cx, window, "escape");
    frame(cx, window);
    assert_eq!(vim_mode(&app, cx), VimMode::Normal, "Esc leaves Insert");
    assert_eq!(text_of(&app, cx), "Xone\ntwo\n", "Esc keeps what was typed");
    assert_eq!(
        vim_caret(&app, cx),
        Some(0),
        "Esc puts the block caret back on the inserted character"
    );
    assert!(
        cx.read(|cx| app.read(cx).is_dirty()),
        "the insertion dirtied the document"
    );

    press(cx, window, "u");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), original, "`u` undoes the whole insert");
    assert_eq!(
        vim_caret(&app, cx),
        Some(0),
        "undo restores the cursor saved before `i`"
    );
    assert!(
        !cx.read(|cx| app.read(cx).is_dirty()),
        "undoing back to the saved text leaves the document clean"
    );

    press(cx, window, "ctrl-r");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "Xone\ntwo\n", "Ctrl-R redoes the insert");
    assert_eq!(
        vim_caret(&app, cx),
        Some(0),
        "redo restores the cursor the undo captured"
    );
    assert!(
        cx.read(|cx| app.read(cx).is_dirty()),
        "the redone text differs from the saved file again"
    );
}

/// `:` must take real digits and `Enter` must place the cursor on that line,
/// after which `dd` deletes it.
///
/// The command line is typed into the Vim buffer, not the text input, so this
/// is the only path that exercises `handle_command_key` → `execute_vim_command`
/// with the document and cursor of a mounted editor.
#[gpui::test]
fn command_line_goto_line_then_delete_line(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("vim-cmdline");
    assert!(Draft::load().is_none(), "no draft in the scratch data dir");

    let original = "one\ntwo\nthree\n";
    let note = sandbox.seed_note("note.md", original);
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);

    press(cx, window, ":");
    frame(cx, window);
    assert_eq!(vim_mode(&app, cx), VimMode::Command, "`:` opens the line");
    assert_eq!(
        command_line(&app, cx).as_deref(),
        Some(":"),
        "the prompt shows the pending command"
    );

    type_text(cx, window, "3");
    frame(cx, window);
    assert_eq!(
        command_line(&app, cx).as_deref(),
        Some(":3"),
        "digits are appended to the command line"
    );
    assert_eq!(
        text_of(&app, cx),
        original,
        "typing a command must not touch the document"
    );

    press(cx, window, "enter");
    frame(cx, window);
    assert_eq!(
        vim_mode(&app, cx),
        VimMode::Normal,
        "Enter runs the command"
    );
    assert_eq!(command_line(&app, cx), None, "the command line is closed");
    // "one\n" + "two\n" is 8 bytes, so line 3 starts at offset 8.
    assert_eq!(
        vim_caret(&app, cx),
        Some(8),
        "`:3` puts the cursor on the first character of line 3"
    );

    press(cx, window, "d");
    press(cx, window, "d");
    frame(cx, window);
    assert_eq!(
        text_of(&app, cx),
        "one\ntwo\n",
        "`dd` deletes the line the cursor is on"
    );
    assert_eq!(
        vim_caret(&app, cx),
        Some(8),
        "the cursor stays at the deleted line's start, now the buffer end"
    );
}

/// Change the note on disk the way another program would.
///
/// The text is longer than what the app wrote, so the `(mtime, len)` stamp
/// differs even on a filesystem with coarse modification times.
fn edit_outside(path: &Path, text: &str) {
    std::fs::write(path, text).expect("outside edit");
}

/// Ask the app's autosave to look at the note now, without waiting out
/// `autosave_ms` (the tick reads the real clock, so a test cannot outrun it
/// without sleeping).
fn autosave(cx: &mut TestAppContext, window: AnyWindowHandle, app: &Entity<MdPad>) {
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| app.autosave_now(cx));
    })
    .expect("autosave");
}

/// A note changed on disk under a dirty buffer must put the conflict question
/// on screen, and "Перезаписать" must write the buffer over the outside edit
/// without the window ever blocking.
///
/// The delete question that follows is answered with a click on its button,
/// in the same window: the two kernel questions never need a native dialog or
/// a second window.
#[gpui::test]
fn conflict_overwrite_writes_and_delete_confirm_removes(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("conflict-overwrite");
    assert!(
        Draft::load().is_none(),
        "the scratch data dir must start without a draft"
    );

    let original = "# Title\n\nbody\n";
    let note = sandbox.seed_note("note.md", original);
    let (window, app) = open_focused(cx, Config::default(), &note);

    type_text(cx, window, "z");
    frame(cx, window);
    assert!(
        cx.read(|cx| app.read(cx).is_dirty()),
        "the buffer has an unsaved edit"
    );

    edit_outside(&note, "внешняя правка\n");
    autosave(cx, window, &app);
    frame(cx, window);

    let (kind, title, message) = cx.read(|cx| {
        let dialog = app
            .read(cx)
            .dialog()
            .expect("the conflict question is on screen");
        (
            dialog.kind(),
            dialog.title().to_owned(),
            dialog.message().to_owned(),
        )
    });
    assert_eq!(
        kind,
        DialogKind::Conflict,
        "an outside edit asks a conflict"
    );
    assert_eq!(title, "Файл изменён на диске");
    assert!(
        message.contains("note.md"),
        "the question names the note: {message:?}"
    );
    assert!(
        message.contains("Перезаписать") && message.contains("Перечитать"),
        "the question explains its answers: {message:?}"
    );

    let typed = text_of(&app, cx);
    press(cx, window, "y");
    frame(cx, window);

    assert!(
        cx.read(|cx| app.read(cx).dialog().is_none()),
        "the question is gone"
    );
    assert_eq!(
        std::fs::read_to_string(&note).expect("the note still exists"),
        typed,
        "overwrite writes the buffer over the outside edit"
    );
    assert!(
        !cx.read(|cx| app.read(cx).is_dirty()),
        "the buffer and the file agree again"
    );

    // The resolved conflict must not be raised again: autosave is free to run.
    autosave(cx, window, &app);
    frame(cx, window);
    assert!(
        cx.read(|cx| app.read(cx).dialog().is_none()),
        "a resolved conflict is not asked about again"
    );

    // Delete asks in the same window, and the answer is a mouse click.
    cx.update_window(window, |_, window, cx| {
        app.update(cx, |app, cx| {
            app.delete_node(note.clone(), false, window, cx)
        });
    })
    .expect("ask to delete");
    frame(cx, window);
    let (title, message) = cx.read(|cx| {
        let dialog = app
            .read(cx)
            .dialog()
            .expect("the delete question is on screen");
        (dialog.title().to_owned(), dialog.message().to_owned())
    });
    assert_eq!(title, "Удалить");
    assert!(message.contains("note.md"), "{message:?}");
    assert!(
        message.contains("необратимо"),
        "without a vault the note is deleted for good: {message:?}"
    );

    let mut view = VisualTestContext::from_window(window, cx);
    let bounds = view
        .debug_bounds("dialog-button-0")
        .expect("the primary button was drawn (selectors exist in debug builds)");
    // The card is laid out inside the window, not beside it: this is the point
    // the click below lands on, so its position is what makes the click real.
    let (width, height) = view.update(|window, _| {
        let size = window.viewport_size();
        (size.width.as_f32(), size.height.as_f32())
    });
    let center = bounds.center();
    let (x, y) = (center.x.as_f32(), center.y.as_f32());
    assert!(
        x > 0. && x < width && y > 0. && y < height,
        "the modal is inside the window: {x}x{y} in {width}x{height}"
    );
    view.simulate_click(center, Modifiers::default());
    view.run_until_parked();
    drop(view);
    frame(cx, window);

    assert!(!note.exists(), "the confirmed delete removed the note");
    assert!(
        cx.read(|cx| app.read(cx).dialog().is_none()),
        "the delete question is gone too"
    );
}

/// "Отмена" on the conflict question must change nothing: the buffer keeps the
/// edits, the file keeps the outside text, and autosave does not reopen the
/// same question behind the answer.
#[gpui::test]
fn conflict_cancel_leaves_buffer_and_disk_untouched(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("conflict-cancel");
    assert!(
        Draft::load().is_none(),
        "the scratch data dir must start without a draft"
    );

    let original = "one\ntwo\n";
    let outside = "внешняя правка, длиннее буфера\n";
    let note = sandbox.seed_note("note.md", original);
    let (window, app) = open_focused(cx, Config::default(), &note);

    type_text(cx, window, "z");
    frame(cx, window);
    edit_outside(&note, outside);
    autosave(cx, window, &app);
    frame(cx, window);

    let before = text_of(&app, cx);
    assert!(
        cx.read(|cx| app.read(cx).dialog().is_some()),
        "the outside edit puts the question on screen"
    );

    // Every key belongs to the question while it is up: a stray letter must
    // not reach the document behind the modal.
    type_text(cx, window, "x");
    frame(cx, window);
    assert_eq!(
        text_of(&app, cx),
        before,
        "the modal swallows keys instead of typing them into the note"
    );
    assert!(
        cx.read(|cx| app.read(cx).dialog().is_some()),
        "a letter that matches no button leaves the question up"
    );

    press(cx, window, "escape");
    frame(cx, window);
    assert!(
        cx.read(|cx| app.read(cx).dialog().is_none()),
        "Esc dismisses the question"
    );
    assert_eq!(text_of(&app, cx), before, "the buffer is untouched");
    assert_eq!(
        std::fs::read_to_string(&note).expect("the note still exists"),
        outside,
        "nothing was written over the outside edit"
    );
    assert!(
        cx.read(|cx| app.read(cx).is_dirty()),
        "the edits are still unsaved, so autosave keeps refusing"
    );

    autosave(cx, window, &app);
    frame(cx, window);
    assert!(
        cx.read(|cx| app.read(cx).dialog().is_none()),
        "dismissing the question does not make autosave ask again"
    );
    assert_eq!(
        std::fs::read_to_string(&note).expect("the note still exists"),
        outside,
        "autosave wrote nothing after the answer"
    );
}

/// The minimum window (720×480, `mdpad-app/src/main.rs`) with a note name far
/// longer than either the status bar or the sidebar panel can show. N-01 and
/// N-02 promised the right-hand status group (modes, settings) stays on screen
/// and the sidebar row keeps its name inside the panel.
///
/// `NoopTextSystem` gives real geometry and zero-width glyphs, so this asserts
/// what geometry can prove — the elements are drawn, non-empty and inside the
/// window/panel. That the cut renders as "…" needs a real text system and is
/// left to manual visual inspection.
#[gpui::test]
fn narrow_window_keeps_status_group_and_sidebar_name_inside_the_window(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("narrow");
    let long = "очень-длинное-имя-заметки-которое-не-помещается-ни-в-панель-ни-в-статус.md";
    let note = sandbox.seed_note(long, "# Заметка\n\nтекст\n");
    // The status bar and the tree need a real document and a real vault.
    sandbox.seed_vault(&sandbox.root, &note);
    let (window, _app) = open_focused(cx, Config::default(), &note);
    cx.simulate_window_resize(window, size(px(720.), px(480.)));
    frame(cx, window);
    // The workspace is measured on the first frame; the panes are laid out from
    // that measurement on the next one.
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    let (width, height) = view.update(|window, _| {
        let size = window.viewport_size();
        (size.width.as_f32(), size.height.as_f32())
    });
    assert_eq!(
        (width, height),
        (720.0, 480.0),
        "the window is at the app minimum"
    );
    let right = view
        .debug_bounds("status-right")
        .expect("the status bar's right group was drawn");
    let panel = view
        .debug_bounds("sidebar-panel")
        .expect("the sidebar panel was drawn");
    let name = view
        .debug_bounds("sidebar-note-name")
        .expect("the long note's row was drawn");
    let editor = view
        .debug_bounds("editor-pane")
        .expect("the editor pane was drawn");
    drop(view);

    // N-01: the modes/settings group keeps its size instead of being pushed
    // past the right edge by the name.
    assert!(
        right.size.width.as_f32() > 0.0 && right.size.height.as_f32() > 0.0,
        "the status right group collapsed: {right:?}"
    );
    assert!(
        right.left().as_f32() >= 0.0 && right.right().as_f32() <= width,
        "the status right group is outside the window: {right:?} in {width}x{height}"
    );
    assert!(
        right.top().as_f32() >= 0.0 && right.bottom().as_f32() <= height,
        "the status right group is outside the window vertically: {right:?} in {width}x{height}"
    );

    // N-02: the row keeps its name inside the panel and the panel inside the
    // window, so the trailing rename glyph cannot be pushed out either.
    assert!(
        panel.size.width.as_f32() > 0.0 && panel.right().as_f32() <= width,
        "the sidebar panel is outside the window: {panel:?} in {width}"
    );
    assert!(
        name.size.width.as_f32() > 0.0,
        "the note name has no width at all: {name:?}"
    );
    assert!(
        name.left().as_f32() >= panel.left().as_f32()
            && name.right().as_f32() <= panel.right().as_f32() + 0.5,
        "the note name is cut by the panel edge instead of ending in an ellipsis: \
         {name:?} in {panel:?}"
    );

    // The editor follows the panel rather than starting inside it.
    assert!(
        editor.left().as_f32() >= panel.right().as_f32() && editor.right().as_f32() <= width,
        "the editor is misplaced: {editor:?} after {panel:?} in {width}"
    );
}

/// VIS-08: the HUD's fixed rails (192 and 252 in `examples/hud/layout.json`)
/// must not push the workspace's content out of the window at the minimum
/// window size. The layout here is the HUD shape, not the HUD's own file, so
/// the test does not depend on the example staying byte-identical.
///
/// Before the fix the rails were `flex_none` and the editor was handed an
/// invented 160 px even though the slot had ~22 px: its bounds ended 34 px
/// past the workspace's right edge.
#[gpui::test]
fn hud_rails_leave_the_workspace_content_inside_its_slot(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("hud-min");
    let note = sandbox.seed_note("note.md", "text\n");
    sandbox.seed_vault(&sandbox.root, &note);
    sandbox.seed_layout(
        r#"{
            "type": "column",
            "children": [
                {"type": "row", "style": {"flex": 1.0}, "children": [
                    {"type": "column", "style": {"width": 192.0}, "children": [
                        {"type": "text", "text": "LEFT RAIL"}]},
                    {"type": "slot", "slot": "workspace", "style": {"flex": 1.0}},
                    {"type": "column", "style": {"width": 252.0}, "children": [
                        {"type": "text", "text": "RIGHT RAIL"}]}
                ]}
            ]
        }"#,
    );
    let (window, _app) = open_focused(cx, Config::default(), &note);
    cx.simulate_window_resize(window, size(px(720.), px(480.)));
    frame(cx, window);
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    let (width, _) = view.update(|window, _| {
        let size = window.viewport_size();
        (size.width.as_f32(), size.height.as_f32())
    });
    let workspace = view
        .debug_bounds("workspace")
        .expect("the workspace slot was drawn");
    let panel = view
        .debug_bounds("sidebar-panel")
        .expect("the sidebar panel was drawn");
    let editor = view
        .debug_bounds("editor-pane")
        .expect("the editor pane was drawn");
    drop(view);

    assert!(
        workspace.left().as_f32() >= 190.0 && workspace.size.width.as_f32() > 0.0,
        "the workspace did not get the room left by the 192 px rail: {workspace:?}"
    );
    assert!(
        workspace.right().as_f32() <= width,
        "the workspace is outside the window: {workspace:?} in {width}"
    );
    assert!(
        panel.right().as_f32() <= workspace.right().as_f32() + 0.5,
        "the sidebar is outside the workspace: {panel:?} in {workspace:?}"
    );
    assert!(
        editor.left().as_f32() >= panel.right().as_f32()
            && editor.right().as_f32() <= workspace.right().as_f32() + 0.5,
        "the pane paints outside the workspace slot: {editor:?} in {workspace:?}"
    );
}

/// First node with a fixed width — the "pinned" rail shape `layout.json` uses.
fn fixed_width_node(node: &Node) -> Option<&Node> {
    if node.style.width.is_some() {
        return Some(node);
    }
    node.children.iter().find_map(fixed_width_node)
}

/// VIS-01 / N-10: a theme that sets `radius = 0` reaches both halves of the
/// UI — the widgets (which read the theme radius every frame) and a node that
/// only exists in `layout.json`.
///
/// Before the fix the node fell back to `radius.unwrap_or(0.0)` and was only
/// rounded when it also had a border, so a layout could never follow the
/// theme at all: HUD ended up with 4 on panels and 7 on controls.
#[gpui::test]
fn theme_radius_zero_reaches_widgets_and_layout_nodes(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("radius-zero");
    let note = sandbox.seed_note("note.md", "text\n");
    sandbox.seed_vault(&sandbox.root, &note);
    sandbox.seed_layout(
        r#"{
            "type": "column",
            "children": [
                {"type": "slot", "slot": "toolbar", "style": {"height": 40.0}},
                {"type": "row", "style": {"flex": 1.0}, "children": [
                    {"type": "column", "style": {"width": 200.0}, "children": [
                        {"type": "text", "text": "RAIL"}]},
                    {"type": "slot", "slot": "workspace", "style": {"flex": 1.0}}
                ]}
            ]
        }"#,
    );
    let mut config = Config::default();
    config.ui.radius = 0.0;
    let (window, app) = open_app(cx, config);
    frame(cx, window);

    // Widget side: every control (sidebar rows, dialogs, inputs, the text
    // view's tables and code blocks) reads the theme radius, and `apply`
    // writes `ui.radius` into it.
    let theme_radius = cx.read(|cx| Theme::global(cx).radius);
    assert_eq!(
        theme_radius,
        px(0.0),
        "the theme radius is not the configured one"
    );

    // Layout side: the same `ui.radius`, on a node that has no radius of its
    // own and no border to hang one on.
    let config = cx.read(|cx| app.read(cx).config().clone());
    let layout = layout_spec::load(&config);
    let rail = fixed_width_node(&layout).expect("the seeded layout has a pinned rail");
    assert_eq!(rail.style.radius, None, "the rail should not name a radius");
    assert_eq!(
        node_radius(&rail.style, &config.ui),
        0.0,
        "a pinned node still paints a radius the theme never set"
    );
}

/// VIS-03 / VIS-05: the extra tokens reach the live theme, and the roles the
/// UI already read (`danger`, `warning`, `link`, `table_head`) are fed from
/// them instead of staying engine defaults.
///
/// This proves the value gets to the theme the widgets read; whether the pair
/// reads well on screen is a pixel question. The editor's and
/// preview's selection text colour is *not* covered: both paint a background
/// quad only and expose no text-colour hook, so `select_fg` there would need
/// an engine change.
#[gpui::test]
fn selection_pair_and_messages_come_from_the_theme_tokens(cx: &mut TestAppContext) {
    let _sandbox = Sandbox::new("tokens");
    let mut overrides = ThemeOverrides::default();
    overrides.light.select_fg = Some("#123456".to_owned());
    overrides.light.code_bg = Some("#101010".to_owned());
    overrides.light.quote_bar = Some("#202020".to_owned());
    overrides.light.hr = Some("#303030".to_owned());
    overrides.light.link = Some("#0055cc".to_owned());
    overrides.light.error = Some("#cc0000".to_owned());
    overrides.light.warn = Some("#cc8800".to_owned());
    overrides.light.table_head = Some("#404040".to_owned());
    let config = Config::default();
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(cx, ThemeKind::Light, &config.ui, &overrides);
    });

    let tokens = cx.read(Tokens::get);
    assert_eq!(tokens.select_fg, rgba(0x123456ff).into());
    assert_eq!(tokens.code_bg, rgba(0x101010ff).into());
    assert_eq!(tokens.quote_bar, rgba(0x202020ff).into());
    assert_eq!(tokens.hr, rgba(0x303030ff).into());

    let colors = cx.read(|cx| Theme::global(cx).colors);
    assert_eq!(
        tokens.select_bg, colors.selection,
        "select_bg is the selection colour"
    );
    assert_eq!(colors.link, tokens.link);
    assert_eq!(colors.danger, tokens.error);
    assert_eq!(colors.warning, tokens.warn);
    assert_eq!(colors.table_head, tokens.table_head);
}

/// The preview's rule plugin: a `---` is parsed into its own block so it can
/// be painted in the `hr` token. Drawing the preview must not panic on that
/// path, and must not swallow the rest of the document.
///
/// What it cannot show: the colour of the line or its spacing — headless
/// text shaping gives no pixels.
#[gpui::test]
fn preview_draws_a_rule_and_keeps_the_text_around_it(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("preview-rule");
    let note = sandbox.seed_note("note.md", "# Title\n\nbefore\n\n---\n\nafter\n");
    sandbox.seed_vault(&sandbox.root, &note);
    let (window, app) = open_app(cx, Config::default());
    frame(cx, window);
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Preview, cx);
        });
    })
    .expect("switch to preview");
    frame(cx, window);
    frame(cx, window);
    assert_eq!(
        text_of(&app, cx),
        "# Title\n\nbefore\n\n---\n\nafter\n",
        "rendering the preview must not touch the document"
    );

    // The rule really is in the element tree (and therefore painted in `hr`),
    // not dropped by the plugin.
    let mut view = VisualTestContext::from_window(window, cx);
    let rule = view.debug_bounds("preview-rule");
    drop(view);
    let rule = rule.expect("the plugin drew no rule for `---`");
    assert!(
        rule.size.width.as_f32() > 0.0 && rule.size.height.as_f32() > 0.0,
        "the rule is not laid out: {rule:?}"
    );
}

/// Draw `note` in Reading mode with `config` and report whether each of the
/// preview's option-tagged elements is in the element tree.
///
/// The tags are the only thing a headless frame can prove: `NoopTextSystem`
/// gives zero glyph advances, so where a `#` lands, how the rule sits against
/// the heading and whether `[x]` lines up with its text are display questions
/// are display questions.
fn preview_markers(
    cx: &mut TestAppContext,
    name: &str,
    markdown: &str,
    config: Config,
) -> (bool, bool, bool) {
    let sandbox = Sandbox::new(name);
    let note = sandbox.seed_note("note.md", markdown);
    sandbox.seed_vault(&sandbox.root, &note);
    let (window, app) = open_app(cx, config);
    frame(cx, window);
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Preview, cx);
        });
    })
    .expect("switch to preview");
    frame(cx, window);
    frame(cx, window);
    assert_eq!(text_of(&app, cx), markdown, "the preview must not edit");

    let mut view = VisualTestContext::from_window(window, cx);
    let marks = view.debug_bounds("preview-heading-mark").is_some();
    let rules = view.debug_bounds("preview-heading-rule").is_some();
    let mono = view.debug_bounds("preview-task-mono").is_some();
    let heading = view.debug_bounds("preview-heading-text");
    drop(view);
    if let Some(heading) = heading {
        // The heading text is drawn by a nested `TextView`; a zero-height box
        // would mean the heading collapsed into nothing.
        assert!(
            heading.size.height.as_f32() > 0.0,
            "the marked heading has no line box: {heading:?}"
        );
    }
    (marks, rules, mono)
}

const PREVIEW_OPTION_NOTE: &str = "# Title\n\n## Sub\n\n- [x] done\n- [ ] todo\n";

/// The default `[preview]` adds none of the option nodes,
/// i.e. the tree is the one the engine renders.
///
/// One app per test: a second `MdPad` in the same body leaves the first one's
/// vault watcher running, and its events land on this test's scheduler.
#[gpui::test]
fn preview_options_are_off_by_default(cx: &mut TestAppContext) {
    let (marks, rules, mono) = preview_markers(
        cx,
        "preview-default",
        PREVIEW_OPTION_NOTE,
        Config::default(),
    );
    assert!(!marks, "heading marks are off by default");
    assert!(!rules, "heading rules are off by default");
    assert!(!mono, "task markers are boxes by default");
}

/// Each `[preview]` option adds its own node.
#[gpui::test]
fn preview_heading_and_task_options_change_the_tree(cx: &mut TestAppContext) {
    let mut config = Config::default();
    config.preview.heading_marks = Some(true);
    config.preview.heading_rules = Some(true);
    config.preview.mono_task_markers = Some(true);
    let (marks, rules, mono) =
        preview_markers(cx, "preview-options-on", PREVIEW_OPTION_NOTE, config);
    assert!(marks, "heading_marks must draw the `#` prefix");
    assert!(rules, "heading_rules must draw a rule under H1/H2");
    assert!(mono, "mono_task_markers must draw `[x]`/`[ ]`");
}

/// The rules belong to H1/H2 only; H3 and deeper are ruled by nothing, which is
/// why `heading_rules` is a preview concern and not a theme one.
#[gpui::test]
fn preview_heading_rules_stop_after_h2(cx: &mut TestAppContext) {
    let mut config = Config::default();
    config.preview.heading_rules = Some(true);
    let (_, rules, _) = preview_markers(cx, "preview-rules-h2", "### Only H3\n", config);
    assert!(!rules, "H3 must not get a rule");
}

/// `ui.glyph_icons = true` must replace the SVG in the
/// toolbar and in the status mode switcher, not just in the sidebar tree.
///
/// The shared helper (`MdPad::icon`) draws either the SVG or a glyph in the
/// same `size`×`size` slot; only the branch it takes is tagged for the test
/// (`icon-<name>` on the SVG, `glyph-<name>` on the text box), so "a glyph and
/// no image" is observable without a screenshot. `NoopTextSystem` reports zero
/// glyph advances: the slot's box is real, but baseline alignment and whether
/// the theme font has every character are display questions.
#[gpui::test]
fn glyph_icons_replace_the_toolbar_and_mode_svgs(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("glyphs-on");
    let _note = sandbox.seed_note("note.md", "text\n");
    let mut config = Config::default();
    config.ui.glyph_icons = true;
    let (window, _app) = open_app(cx, config);
    frame(cx, window);
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    let toolbar = view.debug_bounds("toolbar").expect("the toolbar was drawn");
    let bold = view
        .debug_bounds("glyph-bold")
        .expect("the bold button paints no text glyph");
    let modes = view
        .debug_bounds("status-modes")
        .expect("the mode switcher was drawn");
    let edit = view
        .debug_bounds("glyph-edit")
        .expect("the edit mode button paints no text glyph");
    for selector in ["icon-bold", "icon-edit"] {
        assert!(
            view.debug_bounds(selector).is_none(),
            "{selector} is still drawn as an SVG with glyph_icons on"
        );
    }
    drop(view);

    assert!(
        (toolbar.size.height.as_f32() - 40.0).abs() < 0.5,
        "the toolbar height moved: {toolbar:?}"
    );
    assert!(
        bold.size.width.as_f32() == 16.0 && bold.size.height.as_f32() == 16.0,
        "the bold glyph does not fill the SVG's 16×16 slot: {bold:?}"
    );
    assert!(
        edit.size.height.as_f32() > 0.0,
        "the edit mode label has zero height: {edit:?}"
    );
    for (what, glyph, bar) in [("bold", bold, toolbar), ("edit", edit, modes)] {
        assert!(
            glyph.left().as_f32() >= bar.left().as_f32() - 0.5
                && glyph.right().as_f32() <= bar.right().as_f32() + 0.5
                && glyph.top().as_f32() >= bar.top().as_f32() - 0.5
                && glyph.bottom().as_f32() <= bar.bottom().as_f32() + 0.5,
            "the {what} glyph is outside its bar: {glyph:?} in {bar:?}"
        );
    }
}

/// The other half of VIS-02: with the flag off the same two slots are SVG
/// images again, at the same 16×16 size, so the default path is unchanged.
#[gpui::test]
fn svg_icons_stay_when_glyph_icons_is_off(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("glyphs-off");
    let _note = sandbox.seed_note("note.md", "text\n");
    let (window, _app) = open_app(cx, Config::default());
    frame(cx, window);
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    let toolbar = view.debug_bounds("toolbar").expect("the toolbar was drawn");
    let bold = view
        .debug_bounds("icon-bold")
        .expect("the bold button draws no SVG");
    let modes = view
        .debug_bounds("status-modes")
        .expect("the mode switcher was drawn");
    let edit = view
        .debug_bounds("icon-edit")
        .expect("the edit mode button draws no SVG");
    for selector in ["glyph-bold", "glyph-edit"] {
        assert!(
            view.debug_bounds(selector).is_none(),
            "{selector} is drawn as a glyph with glyph_icons off"
        );
    }
    drop(view);

    assert!(
        (toolbar.size.height.as_f32() - 40.0).abs() < 0.5,
        "the toolbar height moved: {toolbar:?}"
    );
    for (what, icon, bar) in [("bold", bold, toolbar), ("edit", edit, modes)] {
        assert!(
            icon.size.width.as_f32() == 16.0 && icon.size.height.as_f32() == 16.0,
            "the {what} SVG no longer fills its 16×16 slot: {icon:?}"
        );
        assert!(
            icon.left().as_f32() >= bar.left().as_f32() - 0.5
                && icon.right().as_f32() <= bar.right().as_f32() + 0.5
                && icon.top().as_f32() >= bar.top().as_f32() - 0.5
                && icon.bottom().as_f32() <= bar.bottom().as_f32() + 0.5,
            "the {what} SVG is outside its bar: {icon:?} in {bar:?}"
        );
    }
}

/// The strip between the sidebar and the panes (`RESIZER_WIDTH` in `app.rs`).
const RESIZER_WIDTH: f32 = 6.0;

/// Expected content column inside a pane, derived from the config alone.
fn expected_column(pane_left: f32, pane_width: f32, config: &Config) -> (f32, f32) {
    let cap = config.layout.preview_max_width.clamp(240., 1600.);
    let geo = layout_spec::ContentColumn::new(
        pane_width,
        &config.layout.content_align,
        config.layout.editor_padding,
        cap,
    );
    (pane_left + geo.offset(pane_width), geo.width)
}

/// Asserts one measured column against the config: the mode geometry, that it
/// stays inside its pane, that the padding is inset once per side, and (in
/// `center`) that it is centred on the pane rather than on the window.
fn assert_content_column(
    pane_left: f32,
    pane_width: f32,
    column: (f32, f32),
    config: &Config,
    window_width: f32,
    label: &str,
) {
    let (col_left, col_right) = column;
    let col_width = col_right - col_left;
    let pane_right = pane_left + pane_width;
    let (expected_left, expected_width) = expected_column(pane_left, pane_width, config);
    assert!(
        (col_left - expected_left).abs() <= 1.0 && (col_width - expected_width).abs() <= 1.0,
        "{label}: column {col_left}..{col_right} (w {col_width}) != expected \
         {expected_left}..{} (w {expected_width})",
        expected_left + expected_width
    );
    assert!(
        col_left >= pane_left - 1.0 && col_right <= pane_right + 1.0,
        "{label}: column {col_left}..{col_right} escapes its pane {pane_left}..{pane_right}"
    );
    let cap = config.layout.preview_max_width.clamp(240., 1600.);
    let geo = layout_spec::ContentColumn::new(
        pane_width,
        &config.layout.content_align,
        config.layout.editor_padding,
        cap,
    );
    let start = col_left - pane_left;
    let end = pane_right - col_right;
    assert!(
        start >= geo.padding - 1.0 && end >= geo.padding - 1.0,
        "{label}: padding {start}..{end} is not inset once per side (padding {})",
        geo.padding
    );
    if config.layout.content_align == "center" {
        let pane_center = pane_left + pane_width / 2.0;
        let column_center = (col_left + col_right) / 2.0;
        assert!(
            (column_center - pane_center).abs() <= 1.0,
            "{label}: centre mode is not centred on the workspace slot: \
             column {column_center}, slot {pane_center}"
        );
        assert!(
            (column_center - window_width / 2.0).abs() > 1.0,
            "{label}: centre mode used the window centre {} instead of the slot {pane_center}",
            window_width / 2.0
        );
    }
}

/// The three content modes measured against the workspace slot.
///
/// A rails layout offsets the workspace slot inside the window, so a column
/// centred on the window (or laid out from `window.viewport_size()`) is caught:
/// the expected numbers come from the pane the slot actually handed the module
/// and from `layout.editor_padding` / `layout.preview_max_width`.
#[gpui::test]
fn content_modes_follow_the_workspace_slot(cx: &mut TestAppContext) {
    use mdpad_core::store::ViewMode;
    let rails = r#"{
        "type": "column",
        "children": [
            {"type": "row", "style": {"flex": 1.0}, "children": [
                {"type": "column", "style": {"width": 192.0}, "children": [
                    {"type": "text", "text": "LEFT RAIL"}]},
                {"type": "slot", "slot": "workspace", "style": {"flex": 1.0}},
                {"type": "column", "style": {"width": 252.0}, "children": [
                    {"type": "text", "text": "RIGHT RAIL"}]}
            ]}
        ]
    }"#;
    let mut config = Config::default();
    config.layout.sidebar_width = 200.0;
    config.layout.editor_padding = 64.0;
    config.layout.preview_max_width = 600.0;

    for &width in &[720.0_f32, 1280.0, 1920.0] {
        for align in ["left", "center", "full"] {
            for mode in [ViewMode::Edit, ViewMode::Split, ViewMode::Preview] {
                let label = format!("{align}/{width}/{mode:?}");
                let sandbox_name = label.replace(['/', ':'], "-");
                let sandbox = Sandbox::new(&format!("content-modes-{sandbox_name}"));
                let note = sandbox.seed_note("note.md", "text\n");
                sandbox.seed_layout(rails);
                config.layout.content_align = align.to_owned();
                let (window, app) = open_focused(cx, config.clone(), &note);
                cx.simulate_window_resize(window, size(px(width), px(800.)));
                frame(cx, window);
                frame(cx, window);
                cx.update_window(window, |_, _, cx| {
                    app.update(cx, |app, cx| app.set_mode(mode, cx));
                })
                .unwrap();
                frame(cx, window);
                frame(cx, window);

                let mut view = VisualTestContext::from_window(window, cx);
                let workspace = view
                    .debug_bounds("workspace")
                    .expect("the workspace slot was drawn");
                let editor_pane = view.debug_bounds("editor-pane");
                let preview_pane = view.debug_bounds("preview-pane");
                let editor_column = view.debug_bounds("editor-column");
                let preview_column = view.debug_bounds("preview-column");
                let workspace_right = workspace.right().as_f32();
                let workspace_left = workspace.left().as_f32();

                if let Some(pane) = editor_pane {
                    let column = editor_column.expect("the editor column was drawn");
                    let bounds = (column.left().as_f32(), column.right().as_f32());
                    assert_content_column(
                        pane.left().as_f32(),
                        pane.size.width.as_f32(),
                        bounds,
                        &config,
                        width,
                        &label,
                    );
                    assert!(
                        column.left().as_f32() >= workspace_left - 1.0
                            && column.right().as_f32() <= workspace_right + 1.0,
                        "{label}: editor column {bounds:?} leaves the workspace slot"
                    );
                }
                if let Some(pane) = preview_pane {
                    let column = preview_column.expect("the preview column was drawn");
                    let bounds = (column.left().as_f32(), column.right().as_f32());
                    assert_content_column(
                        pane.left().as_f32(),
                        pane.size.width.as_f32(),
                        bounds,
                        &config,
                        width,
                        &label,
                    );
                    assert!(
                        column.left().as_f32() >= workspace_left - 1.0
                            && column.right().as_f32() <= workspace_right + 1.0,
                        "{label}: preview column {bounds:?} leaves the workspace slot"
                    );
                }
                drop(view);
            }
        }
    }
}

/// Default settings keep today's numbers: at the default 1200 px window in the
/// default split view both panes are narrower than `preview_max_width`, so the
/// column is the padded pane and the modes agree.
#[gpui::test]
fn content_modes_default_look_unchanged(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("content-modes-default");
    let note = sandbox.seed_note("note.md", "text\n");
    let (window, _app) = open_focused(cx, Config::default(), &note);
    cx.simulate_window_resize(window, size(px(1200.), px(820.)));
    frame(cx, window);
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    let editor = view
        .debug_bounds("editor-column")
        .expect("the editor column was drawn");
    let preview = view
        .debug_bounds("preview-column")
        .expect("the preview column was drawn");
    drop(view);

    // content starts after the 248 px sidebar + 6 px resizer; the 945 px
    // split gives two 472.5 px panes, and 2 × 28 px of padding leaves 416.5.
    // The editor pane starts at 254, the preview pane right after the 1 px
    // divider at 727.5.
    let content_left = 248.0 + RESIZER_WIDTH;
    for (name, column, expected_left) in [
        ("editor", editor, content_left + 28.0),
        ("preview", preview, content_left + 473.5 + 28.0),
    ] {
        assert!(
            (column.left().as_f32() - expected_left).abs() <= 1.0,
            "{name} column starts at {}, expected {}",
            column.left().as_f32(),
            expected_left
        );
        assert!(
            (column.size.width.as_f32() - 416.5).abs() <= 1.0,
            "{name} column is {} wide, expected 416.5",
            column.size.width.as_f32()
        );
    }
}

/// The editor's live selection, as the text input owns it.
fn selection_of(app: &Entity<MdPad>, cx: &TestAppContext) -> std::ops::Range<usize> {
    cx.read(|cx| app.read(cx).editor_state().read(cx).selected_range())
}

/// Drag the sidebar resizer to `target` and report the width it showed while
/// the button was still down.
fn drag_resizer_to(cx: &mut TestAppContext, window: AnyWindowHandle, target: f32) -> f32 {
    let panel = {
        let mut view = VisualTestContext::from_window(window, cx);
        view.debug_bounds("sidebar-panel")
            .expect("the sidebar was drawn")
    };
    let y = panel.center().y;
    let start = gpui::point(px(panel.right().as_f32() + 3.0), y);
    let mut view = VisualTestContext::from_window(window, cx);
    view.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::default());
    // The first move past the 2 px threshold starts the drag; the window-level
    // `on_drag_move` only sees the ones after it.
    view.simulate_mouse_move(
        gpui::point(px(start.x.as_f32() + 8.0), y),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    let at_target = gpui::point(px(target), y);
    view.simulate_mouse_move(at_target, gpui::MouseButton::Left, Modifiers::default());
    view.simulate_mouse_move(at_target, gpui::MouseButton::Left, Modifiers::default());
    view.run_until_parked();
    let during = view
        .debug_bounds("sidebar-panel")
        .expect("the sidebar is still drawn")
        .size
        .width
        .as_f32();
    view.simulate_mouse_up(at_target, gpui::MouseButton::Left, Modifiers::default());
    view.run_until_parked();
    during
}

/// Drag over the characters `from..=to` with the real pointer.
fn drag_selection(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    app: &Entity<MdPad>,
    from: usize,
    to: usize,
) {
    let state = cx.read(|cx| app.read(cx).editor_state().clone());
    let start = cx
        .read(|cx| state.read(cx).range_to_bounds(&(from..from + 1)))
        .expect("the selection start was laid out");
    let end = cx
        .read(|cx| state.read(cx).range_to_bounds(&(to..to + 1)))
        .expect("the selection end was laid out");
    let mut view = VisualTestContext::from_window(window, cx);
    view.simulate_mouse_down(
        start.center(),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    view.simulate_mouse_move(end.center(), gpui::MouseButton::Left, Modifiers::default());
    view.simulate_mouse_up(end.center(), gpui::MouseButton::Left, Modifiers::default());
    view.run_until_parked();
}

/// A user edit made through Settings must survive the one-second config poll
/// even while a preset is active, and the preset's own typography must stay out
/// of `config.toml`.
#[gpui::test]
fn settings_edits_survive_the_reload_poll_with_a_preset_active(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("settings-preset-survive");
    let note = sandbox.seed_note("note.md", "text\n");
    mdpad_core::themes::ensure_setup();
    mdpad_core::themes::set_active(Some("tuff")).unwrap();
    let user = Config::load_user();
    assert_eq!(
        user.ui.font_size, 13.0,
        "the preset must not be on disk yet"
    );
    let (window, app) = open_focused(cx, user, &note);
    frame(cx, window);
    assert_eq!(
        cx.read(|cx| app.read(cx).config().ui.font_size),
        14.0,
        "the preset applies in memory"
    );

    app.update(cx, |app, cx| {
        let mut ui = app.config().ui.clone();
        ui.font_size = 18.0;
        let layout = app.config().layout.clone();
        app.apply_settings(ui, layout, cx);
        let mut preview = app.config().preview.clone();
        preview.heading_marks = Some(false);
        app.apply_preview(preview, cx);
    });
    cx.run_until_parked();

    // The file holds the user's values, never the preset's.
    let saved: Config = {
        let text = std::fs::read_to_string(mdpad_core::config::config_path()).expect("config.toml");
        toml::from_str(&text).expect("the saved config parses")
    };
    assert_eq!(saved.ui.font_size, 18.0);
    assert_eq!(
        saved.ui.radius, 7.0,
        "preset typography leaked into the file"
    );
    assert_eq!(saved.ui.font_family, "Noto Sans");
    assert_eq!(saved.preview.heading_marks, Some(false));

    // The poll re-reads the file; both edits survive it.
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let (font_size, radius, marks) = cx.read(|cx| {
        let app = app.read(cx);
        (
            app.config().ui.font_size,
            app.config().ui.radius,
            app.config().preview.heading_marks,
        )
    });
    assert_eq!(font_size, 18.0, "the poll resurrected the preset value");
    assert_eq!(
        radius, 0.0,
        "a field the user did not touch must follow the preset"
    );
    assert_eq!(marks, Some(false));

    // Switching presets stays reversible: the pinned edit survives, the rest
    // follows the now-inactive preset's replacement (the user's own value).
    // Removing the pointer file does not touch a watched mtime, so bump the
    // config file to wake the poll (Settings itself reloads immediately).
    mdpad_core::themes::set_active(None).unwrap();
    let path = mdpad_core::config::config_path();
    let body = std::fs::read_to_string(&path).expect("config.toml");
    std::fs::write(&path, body).expect("touch config.toml");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let (font_size, radius) = cx.read(|cx| {
        let app = app.read(cx);
        (app.config().ui.font_size, app.config().ui.radius)
    });
    assert_eq!(font_size, 18.0, "switching presets lost the user's edit");
    assert_eq!(radius, 7.0, "the user's own radius must come back");
}

/// Dragging the resizer commits the dragged width, and the one-second poll
/// does not put the preset's width back.
#[gpui::test]
fn sidebar_drag_width_survives_the_reload_poll(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("sidebar-drag-survives");
    let root = sandbox.root.join("vault");
    std::fs::create_dir_all(&root).unwrap();
    let note = sandbox.seed_note("note.md", "text\n");
    sandbox.seed_vault(&root, &note);
    mdpad_core::themes::ensure_setup();
    mdpad_core::themes::set_active(Some("tuff")).unwrap();
    let user = Config::load_user();
    assert_eq!(
        user.layout.sidebar_width, 248.0,
        "the preset width is not on disk"
    );
    let (window, app) = open_focused(cx, user, &note);
    frame(cx, window);
    assert_eq!(
        cx.read(|cx| app.read(cx).config().layout.sidebar_width),
        256.0,
        "the preset width applies in memory"
    );

    for target in [320.0, 220.0] {
        let during = drag_resizer_to(cx, window, target);
        assert!(
            (during - target).abs() < 0.5,
            "the drag showed {during}, wanted {target}"
        );
        let committed = cx.read(|cx| app.read(cx).config().layout.sidebar_width);
        assert!(
            (committed - target).abs() < 0.5,
            "releasing committed {committed}, wanted {target}"
        );
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let polled = cx.read(|cx| app.read(cx).config().layout.sidebar_width);
        assert!(
            (polled - target).abs() < 0.5,
            "the reload poll reverted {target} back to {polled}"
        );
    }
}

/// A mouse selection feeds the Vim visual state: `v` keeps it and `d` deletes
/// exactly what was highlighted.
#[gpui::test]
fn mouse_selection_feeds_vim_visual(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("mouse-vim");
    let note = sandbox.seed_note("note.md", "hello world\nsecond line\n");
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);
    frame(cx, window);

    drag_selection(cx, window, &app, 0, 4);
    assert_eq!(selection_of(&app, cx), 0..5, "the drag selected `hello`");

    press(cx, window, "v");
    assert_eq!(vim_mode(&app, cx), VimMode::Visual);
    assert_eq!(
        selection_of(&app, cx),
        0..5,
        "`v` must keep the mouse selection, not collapse to the caret"
    );
    assert_eq!(vim_caret(&app, cx), Some(4));

    press(cx, window, "d");
    assert_eq!(text_of(&app, cx), " world\nsecond line\n");
    assert_eq!(vim_mode(&app, cx), VimMode::Normal);
}

/// `y` on a mouse selection yanks it, so the selection is a register write and
/// not just a paint.
#[gpui::test]
fn mouse_selection_yanks_with_vim(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("mouse-vim-yank");
    let note = sandbox.seed_note("note.md", "hello world\n");
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);
    frame(cx, window);

    drag_selection(cx, window, &app, 0, 4);
    for key in ["\"", "+", "y"] {
        press(cx, window, key);
    }
    let clipboard = cx.read(|cx| {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .map(|text| text.to_owned())
    });
    assert_eq!(clipboard.as_deref(), Some("hello"));
    assert_eq!(vim_mode(&app, cx), VimMode::Normal);
}

/// The status bar's icons must follow the UI size. They were hard-coded to 16
/// while the text around them used `ui.small_size`, so changing the interface
/// size left the icons behind.
#[gpui::test]
fn status_icons_follow_the_ui_size(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("status-icons");
    let note = sandbox.seed_note("note.md", "one\ntwo\n");
    let mut config = Config::default();
    config.ui.small_size = 11.0;
    config.ui.glyph_icons = true;
    let (window, _app) = open_focused(cx, config, &note);

    let mut view = VisualTestContext::from_window(window, cx);
    let icon = view
        .debug_bounds("glyph-settings")
        .expect("the status settings icon was drawn");
    let (w, h) = (icon.size.width.as_f32(), icon.size.height.as_f32());
    drop(view);
    assert!(
        (w - 16.0).abs() < 0.01 && (h - 16.0).abs() < 0.01,
        "ui.small_size 11 should give a 16px status icon, got {w}x{h}"
    );
}

/// The same, at a larger interface size: the icon grows with `ui.small_size`
/// instead of staying at the old hard-coded 16.
#[gpui::test]
fn status_icons_grow_with_a_larger_ui(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("status-icons-large");
    let note = sandbox.seed_note("note.md", "one\ntwo\n");
    let mut config = Config::default();
    config.ui.small_size = 15.0;
    config.ui.glyph_icons = true;
    let (window, _app) = open_focused(cx, config, &note);

    let mut view = VisualTestContext::from_window(window, cx);
    let icon = view
        .debug_bounds("glyph-settings")
        .expect("the status settings icon was drawn");
    let (w, h) = (icon.size.width.as_f32(), icon.size.height.as_f32());
    drop(view);
    assert!(
        (w - 20.0).abs() < 0.01 && (h - 20.0).abs() < 0.01,
        "ui.small_size 15 should give a 20px status icon, got {w}x{h}"
    );
}

/// The Document tab edits mono_font_size; read mode must follow it. The
/// interface font_size lives on the Appearance tab and must not affect it.
#[gpui::test]
fn document_font_size_reaches_read_mode(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("document-font");
    let note = sandbox.seed_note("note.md", "one\ntwo\n");
    let (_window, app) = open_focused(cx, Config::default(), &note);

    let (ui, layout) = cx.read(|cx| {
        let config = app.read(cx).config();
        (config.ui.clone(), config.layout.clone())
    });
    let default_preview_size = cx.read(|cx| app.read(cx).config().preview.font_size);
    assert_eq!(
        default_preview_size, None,
        "by default the reading pane follows the document font"
    );

    let mut changed = ui.clone();
    changed.mono_font_size = 20.0;
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.apply_settings(changed.clone(), layout.clone(), cx)
        });
    });

    let preview_size = cx.read(|cx| app.read(cx).config().preview.font_size);
    assert_eq!(
        preview_size,
        Some(20.0),
        "the reading pane must use the new document font size"
    );

    // A second change used to be ignored: the first one pinned [preview] and
    // the mirror was guarded by `pinned.is_none()`, freezing read mode at 20.
    let mut again = changed.clone();
    again.mono_font_size = 18.0;
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.apply_settings(again.clone(), layout.clone(), cx)
        });
    });
    let preview_size = cx.read(|cx| app.read(cx).config().preview.font_size);
    assert_eq!(
        preview_size,
        Some(18.0),
        "a second document font change must also reach read mode"
    );

    // The Appearance tab's interface font must NOT drive read mode.
    let mut appearance = again.clone();
    appearance.font_size = 22.0;
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.apply_settings(appearance.clone(), layout.clone(), cx)
        });
    });
    let preview_size = cx.read(|cx| app.read(cx).config().preview.font_size);
    assert_eq!(
        preview_size,
        Some(18.0),
        "the interface font must not leak into the reading pane"
    );
}

/// Everything a reload must leave alone, rounded so a subpixel layout jitter
/// does not hide a real reset. `debug_bounds` is a structural measurement —
/// `NoopTextSystem` gives no glyph advances, so this is not a pixel check.
#[allow(clippy::type_complexity)]
fn editor_snapshot(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    app: &Entity<MdPad>,
) -> (
    String,
    String,
    std::ops::Range<usize>,
    (f32, f32),
    [f32; 4],
    bool,
) {
    let entity = format!(
        "{:?}",
        cx.read(|cx| app.read(cx).editor_state().entity_id())
    );
    let focus = cx.read(|cx| {
        format!(
            "{:?}",
            app.read(cx)
                .editor_state()
                .read(cx)
                .presentation()
                .focus_handle()
        )
    });
    let selection = selection_of(app, cx);
    let scroll = cx.read(|cx| app.read(cx).editor_state().read(cx).scroll_offset());
    let bounds = {
        let mut view = VisualTestContext::from_window(window, cx);
        let bounds = view.debug_bounds("editor-pane").expect("editor was drawn");
        drop(view);
        [
            bounds.origin.x.as_f32(),
            bounds.origin.y.as_f32(),
            bounds.size.width.as_f32(),
            bounds.size.height.as_f32(),
        ]
    };
    let focused = cx
        .update_window(window, |_, window, cx| {
            app.read(cx)
                .editor_state()
                .read(cx)
                .presentation()
                .focus_handle()
                .is_focused(window)
        })
        .expect("query editor focus");
    (
        entity,
        focus,
        selection,
        (scroll.x.as_f32(), scroll.y.as_f32()),
        bounds,
        focused,
    )
}

/// The one-second config poll and an autosave draft write must not
/// rebuild the editor, move focus, drop the selection, reset the scroll offset
/// or churn the editor's geometry. `[preview] heading_marks` is the observable
/// marker that the poll actually ran, and it does not touch the editor layout.
#[gpui::test]
fn hot_reload_and_draft_write_preserve_editor_state(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("hot-reload-editor-state");
    let note = sandbox.seed_note("note.md", &"alpha beta gamma delta\n".repeat(160));
    let (window, app) = open_focused(cx, Config::default(), &note);
    frame(cx, window);

    // A real pointer selection, then a real scroll offset in a long note.
    drag_selection(cx, window, &app, 6, 10);
    frame(cx, window);
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.editor_state().update(cx, |state, cx| {
                state.set_scroll_offset(gpui::point(px(0.0), px(-240.0)), cx);
            });
        });
    })
    .expect("set the scroll offset");
    frame(cx, window);

    let before = editor_snapshot(cx, window, &app);
    assert!(!before.2.is_empty(), "the selection was set up");
    assert!(before.3 .1 < 0.0, "the scroll offset was not established");
    assert!(before.5, "the editor was focused before the reload");

    let config_path = mdpad_core::config::config_path();
    std::fs::create_dir_all(config_path.parent().expect("config parent")).expect("config dir");
    std::fs::write(&config_path, "[preview]\nheading_marks = false\n").expect("write config");

    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    frame(cx, window);
    assert_eq!(
        cx.read(|cx| app.read(cx).config().preview.heading_marks),
        Some(false),
        "the one-second poll did not re-read config.toml"
    );

    // A draft write through the public path the app uses for mode changes.
    // Pass the *current* mode: a real mode switch would legitimately resize the
    // pane and hide the churn this test is looking for.
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            let mode = app.mode();
            app.set_mode(mode, cx);
        });
    })
    .expect("write the draft");
    frame(cx, window);

    let after = editor_snapshot(cx, window, &app);
    assert_eq!(after.0, before.0, "the editor entity was rebuilt");
    assert_eq!(after.1, before.1, "the editor focus handle was replaced");
    assert_eq!(after.2, before.2, "the selection was dropped");
    assert!(
        (after.3 .0 - before.3 .0).abs() < 0.1 && (after.3 .1 - before.3 .1).abs() < 0.1,
        "the scroll offset moved: {:?} -> {:?}",
        before.3,
        after.3
    );
    for (old, new) in before.4.iter().zip(after.4.iter()) {
        assert!(
            (old - new).abs() < 0.1,
            "the editor geometry churned: {:?} -> {:?}",
            before.4,
            after.4
        );
    }
    assert_eq!(after.5, before.5, "the editor lost focus");
    assert!(after.5, "the editor must still be focused after a reload");
}

/// The 1px border joins around the sidebar header, toolbar,
/// resizer and status bar. For both `toolbar_in_editor` values and two window
/// sizes, every pair of edges that shares a border line must be exactly
/// adjacent: no gap, no overlap, one owner per segment.
///
/// `debug_bounds` reports border-box bounds: the toolbar's `toolbar_height`
/// already includes its 1px bottom border, and the status bar's `status_height`
/// already includes its 1px top border. So the workspace may start exactly at
/// `toolbar.bottom` — adding 1 would double-count the shared border.
#[gpui::test]
fn border_joins_meet_exactly(cx: &mut TestAppContext) {
    let bar_h = Config::default().ui.toolbar_height;
    let status_h = Config::default().ui.status_height;
    let join = |a: f32, b: f32, what: &str| {
        assert!((a - b).abs() <= 0.01, "{what}: {a} != {b}");
    };
    // (left, top, right, bottom) of a `debug_selector`-tagged element.
    let get = |view: &mut VisualTestContext, selector: &'static str| {
        let b = view
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} was not drawn"));
        (
            b.left().as_f32(),
            b.top().as_f32(),
            b.right().as_f32(),
            b.bottom().as_f32(),
        )
    };

    for tied in [false, true] {
        for (width, height) in [(720.0, 480.0), (1280.0, 800.0)] {
            let _sandbox = Sandbox::new(&format!("joins-{tied}-{width}"));
            let mut config = Config::default();
            config.layout.toolbar_in_editor = tied;
            let (window, _app) = open_app(cx, config);
            frame(cx, window);
            cx.simulate_window_resize(window, size(px(width), px(height)));
            // The workspace is measured on the first frame; panes settle on
            // the next one.
            frame(cx, window);
            frame(cx, window);

            let mut view = VisualTestContext::from_window(window, cx);
            let toolbar = get(&mut view, "toolbar");
            let status = get(&mut view, "status-bar");
            let workspace = get(&mut view, "workspace");
            let panel = get(&mut view, "sidebar-panel");
            let strip = get(&mut view, "resizer-strip");

            // The 6 px resizer is a real strip, not a painted overlay: it
            // continues the sidebar edge and spans exactly the workspace.
            join(strip.2 - strip.0, 6.0, "resizer strip width");
            join(panel.2, strip.0, "sidebar-panel.right == resizer.left");
            join(strip.3, workspace.3, "resizer.bottom == workspace.bottom");

            // The status bar owns the full-width line below the workspace.
            join(status.0, 0.0, "status starts at the left edge");
            join(status.2, width, "status ends at the right edge");
            join(status.3, height, "status ends at the bottom edge");
            join(status.3, status.1 + status_h, "status height");
            join(workspace.3, status.1, "workspace.bottom == status.top");
            join(panel.3, status.1, "sidebar-panel.bottom == status.top");
            join(strip.3, status.1, "resizer.bottom == status.top");

            if !tied {
                // The toolbar owns the full-width line above the workspace.
                join(toolbar.0, 0.0, "toolbar starts at the left edge");
                join(toolbar.2, width, "toolbar ends at the right edge");
                join(toolbar.3, toolbar.1 + bar_h, "toolbar height");
                join(toolbar.3, workspace.1, "toolbar.bottom == workspace.top");
                join(panel.1, workspace.1, "sidebar-panel.top == workspace.top");
                join(strip.1, workspace.1, "resizer.top == workspace.top");
            } else {
                let header = get(&mut view, "sidebar-header");
                let divider = get(&mut view, "header-divider");
                let row = get(&mut view, "header-row");

                // Three owners, three disjoint horizontal segments — together
                // one continuous 1px line from x=0 to the window's right edge.
                join(header.0, 0.0, "sidebar-header starts at the left edge");
                join(header.2, divider.0, "sidebar-header.right == divider.left");
                join(divider.2, toolbar.0, "divider.right == toolbar.left");
                join(toolbar.2, width, "toolbar ends at the right edge");

                // All three bottom borders land on the same y, and that y is
                // the header row's bottom and the main row's top (panel/resizer).
                join(header.3, header.1 + bar_h, "sidebar-header height");
                join(divider.3, divider.1 + bar_h, "header-divider height");
                join(toolbar.3, toolbar.1 + bar_h, "toolbar height");
                join(header.3, divider.3, "header bottom == divider bottom");
                join(divider.3, toolbar.3, "divider bottom == toolbar bottom");
                join(toolbar.3, row.3, "toolbar bottom == header-row bottom");
                join(row.3, panel.1, "header-row.bottom == sidebar-panel.top");
                join(row.3, strip.1, "header-row.bottom == resizer.top");
                join(row.0, 0.0, "header row starts at the left edge");
                join(row.2, width, "header row ends at the right edge");
                join(row.1, workspace.1, "header-row.top == workspace.top");
            }
        }
    }
}

/// A crash-restored buffer whose draft says "saved differs" comes back dirty,
/// with autosave armed, so the restored edit reaches the note instead of
/// sitting in `draft.json` forever.
#[gpui::test]
fn a_dirty_draft_is_restored_as_dirty(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("dirty-draft");
    let on_disk = "on disk\n";
    let note = sandbox.seed_note("note.md", on_disk);
    let restored = "on disk\nplus a draft line\n";
    let draft = Draft {
        name: "note.md".to_owned(),
        path: Some(note.to_string_lossy().into_owned()),
        content: restored.to_owned(),
        saved: on_disk.to_owned(),
        ..Draft::default()
    };
    let path = mdpad_core::store::draft_path();
    std::fs::create_dir_all(path.parent().expect("draft dir")).expect("draft dir");
    std::fs::write(&path, draft.to_json().expect("draft json")).expect("seed draft");

    let (window, app) = open_app(cx, Config::default());
    frame(cx, window);

    assert_eq!(text_of(&app, cx), restored, "the draft text is restored");
    assert!(
        cx.read(|cx| app.read(cx).is_dirty()),
        "content != saved must restore as dirty"
    );

    // The startup timer was armed for exactly this case: one autosave tick
    // writes the restored buffer back to the note.
    autosave(cx, window, &app);
    frame(cx, window);
    assert_eq!(
        std::fs::read_to_string(&note).expect("note still exists"),
        restored,
        "autosave wrote the restored edit to the note"
    );
    assert!(!cx.read(|cx| app.read(cx).is_dirty()), "now it is saved");
}

/// Typing a new name in the sidebar must reach the rename field: `j`/`k`/`d`/
/// `a` used to fire as sidebar commands because the pane kept focus.
#[gpui::test]
fn rename_typing_is_not_read_as_sidebar_commands(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("rename-focus");
    let root = sandbox.root.join("vault");
    std::fs::create_dir_all(&root).unwrap();
    let note = root.join("note.md");
    std::fs::write(&note, "text\n").unwrap();
    sandbox.seed_vault(&root, &note);
    let (window, app) = open_focused(cx, Config::default(), &note);

    press(cx, window, "ctrl-h");
    frame(cx, window);
    press(cx, window, "r");
    frame(cx, window);
    assert!(
        cx.read(|cx| app.read(cx).rename_state().is_some()),
        "`r` started the rename"
    );

    // `d`, `j`, `k`, `a` are also sidebar commands; none may run here.
    type_text(cx, window, "djka");
    frame(cx, window);
    let value = cx.read(|cx| {
        app.read(cx)
            .rename_state()
            .map(|(_, input)| input.read(cx).value().to_owned())
    });
    assert_eq!(
        value.as_deref(),
        Some("djka"),
        "the letters went to the field"
    );

    press(cx, window, "enter");
    frame(cx, window);
    assert!(
        !note.exists() && root.join("djka.md").exists(),
        "Enter committed the typed name"
    );
    assert!(
        cx.read(|cx| app.read(cx).rename_state().is_none()),
        "the field closed"
    );
}

/// `Format` writes through the same path as the other edits, so Vim's `u`
/// takes the whole formatting back as one step.
///
/// The scroll position it also restores cannot be observed here: the headless
/// text system leaves the field unscrolled, `set_scroll_offset` clamps to zero,
/// and only a real window has the overflow that makes the offset stick.
#[gpui::test]
fn format_is_one_undo_step_in_vim(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("format-scroll");
    let long = "one\n".repeat(80) + "bold me\n";
    let note = sandbox.seed_note("note.md", &long);
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);
    frame(cx, window);

    let target = long.find("bold").expect("the marker is in the text");
    cx.update_window(window, |_, window, cx| {
        app.update(cx, |app, cx| {
            app.editor_state().update(cx, |state, cx| {
                state.set_selected_range(target..target + 4, cx)
            });
            app.focus_editor(window, cx);
        });
    })
    .expect("select the word");
    frame(cx, window);

    cx.dispatch_action(window, mdpad_core::app::Bold);
    frame(cx, window);
    assert!(
        text_of(&app, cx).contains("**bold**"),
        "the selection was bolded: {:?}",
        text_of(&app, cx)
    );
    press(cx, window, "escape");
    press(cx, window, "u");
    frame(cx, window);
    assert_eq!(
        text_of(&app, cx),
        long,
        "`u` reverts the formatting as one undo step"
    );
}

/// `R` replaces characters and Backspace puts the old one back, including for
/// characters that arrive through `key_char` (uppercase, Cyrillic).
/// Backspace belongs to the text field unless Vim owns the key: binding it for
/// `vim-normal` unconditionally killed it in plain editing, where the mode is
/// `Normal` too.
#[gpui::test]
fn backspace_deletes_a_character_without_vim(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("backspace-plain");
    let note = sandbox.seed_note("note.md", "abc\n");
    let (window, app) = open_focused(cx, Config::default(), &note);
    frame(cx, window);

    type_text(cx, window, "xy");
    assert_eq!(text_of(&app, cx), "xyabc\n", "typing goes to the note");

    press(cx, window, "backspace");
    assert_eq!(text_of(&app, cx), "xabc\n", "Backspace deletes backwards");
}

/// In Insert mode the field owns Backspace; only Vim's block-cursor modes
/// (`vim-normal`) bind their own. A binding that leaked into Insert would look
/// like a dead key, because the Vim handler does nothing there.
#[gpui::test]
fn vim_insert_and_normal_backspace_differ(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("vim-insert-backspace");
    let note = sandbox.seed_note("note.md", "abc\n");
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);
    frame(cx, window);

    press(cx, window, "i");
    frame(cx, window);
    type_text(cx, window, "xy");
    press(cx, window, "backspace");
    assert_eq!(text_of(&app, cx), "xabc\n", "Insert mode deletes backwards");

    press(cx, window, "escape");
    frame(cx, window);
    press(cx, window, "backspace");
    assert_eq!(
        text_of(&app, cx),
        "xabc\n",
        "Normal mode leaves the text alone"
    );
}

#[gpui::test]
fn vim_replace_restores_the_old_character_on_backspace(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("vim-replace");
    let note = sandbox.seed_note("note.md", "abc\n");
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);
    frame(cx, window);

    press(cx, window, "R");
    type_text(cx, window, "ЖY");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "ЖYc\n", "both characters replaced");

    press(cx, window, "backspace");
    frame(cx, window);
    assert_eq!(
        text_of(&app, cx),
        "Жbc\n",
        "Backspace restores the replaced character"
    );
    assert_eq!(vim_mode(&app, cx), VimMode::Replace);
}

/// Visual mode understands text objects and `o` swaps the ends of the
/// selection, so a following movement extends from the other side.
#[gpui::test]
fn visual_text_objects_and_o_move_the_selection(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("visual-objects");
    let note = sandbox.seed_note("note.md", "one two three\n");
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);
    frame(cx, window);

    press(cx, window, "v");
    press(cx, window, "i");
    press(cx, window, "w");
    assert_eq!(selection_of(&app, cx), 0..3, "`iw` selects the word");

    press(cx, window, "o");
    assert_eq!(
        selection_of(&app, cx),
        0..3,
        "`o` keeps the range, only the ends swap"
    );
    press(cx, window, "l");
    assert_eq!(
        selection_of(&app, cx),
        1..3,
        "the movement now extends from the swapped end"
    );
}

/// `:wq` closes the window only after a successful write. A read-only folder
/// makes the atomic write fail next to the note (`write_atomic` writes its temp
/// file in the same directory), and the window has to stay open with the dirty
/// buffer, not vanish with the edits unsaved.
#[gpui::test]
fn wq_keeps_the_window_when_the_write_fails(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new("wq-fail");
    let dir = sandbox.root.join("locked");
    std::fs::create_dir_all(&dir).unwrap();
    let note = dir.join("note.md");
    std::fs::write(&note, "one\n").unwrap();
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);

    press(cx, window, "i");
    type_text(cx, window, "x");
    press(cx, window, "escape");
    frame(cx, window);
    assert!(cx.read(|cx| app.read(cx).is_dirty()), "the buffer is dirty");

    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555))
        .expect("lock the folder");

    press(cx, window, ":");
    type_text(cx, window, "wq");
    press(cx, window, "enter");
    frame(cx, window);

    let on_disk = std::fs::read_to_string(&note).expect("the note is still there");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755))
        .expect("unlock the folder");

    assert_eq!(on_disk, "one\n", "the failed write left the note alone");
    assert_eq!(cx.windows().len(), 1, "`:wq` kept the window open");
    assert!(
        text_of(&app, cx).contains('x'),
        "the edit is still in the buffer"
    );
    assert!(
        cx.read(|cx| app.read(cx).is_dirty()),
        "the document is still dirty after the failed write"
    );
}

/// `[keymap]` is re-read by the one-second poll: after the file changes, the
/// old chord stops working and the new one runs the action, with no restart.
#[gpui::test]
fn a_reloaded_keymap_binding_takes_effect(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("keymap-reload");
    let note = sandbox.seed_note("note.md", "text\n");
    let (window, app) = open_focused(cx, Config::default(), &note);

    type_text(cx, window, "z");
    frame(cx, window);
    assert!(cx.read(|cx| app.read(cx).is_dirty()), "the buffer is dirty");

    let config_path = mdpad_core::config::config_path();
    std::fs::create_dir_all(config_path.parent().expect("config parent")).expect("config dir");
    std::fs::write(&config_path, "[keymap]\nsave = \"ctrl-alt-s\"\n").expect("write config");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    frame(cx, window);

    press(cx, window, "ctrl-s");
    frame(cx, window);
    assert!(
        cx.read(|cx| app.read(cx).is_dirty()),
        "the old save chord must stop working"
    );

    press(cx, window, "ctrl-alt-s");
    frame(cx, window);
    assert!(
        !cx.read(|cx| app.read(cx).is_dirty()),
        "the reloaded chord runs Save"
    );
    assert!(
        std::fs::read_to_string(&note).expect("note").contains('z'),
        "the note was written"
    );
}

#[gpui::test]
fn explicit_save_raises_conflict_on_outside_edit(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("save-conflict");
    let note = sandbox.seed_note("note.md", "before\n");
    let (window, app) = open_focused(cx, Config::default(), &note);

    type_text(cx, window, "z");
    frame(cx, window);
    edit_outside(&note, "outside\n");

    cx.dispatch_action(window, Save);
    frame(cx, window);

    let kind = cx.read(|cx| app.read(cx).dialog().map(|d| d.kind()));
    assert_eq!(
        kind,
        Some(DialogKind::Conflict),
        "explicit Save must ask instead of overwriting an outside edit"
    );
    assert_eq!(
        std::fs::read_to_string(&note).expect("note"),
        "outside\n",
        "the outside edit stays intact until confirmed"
    );
}

#[gpui::test]
fn copy_paste_keeps_open_note_and_clipboard(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("copy-paste");
    let note = sandbox.seed_note("note.md", "# Note\n");
    let dir = sandbox.root.join("sub");
    std::fs::create_dir_all(&dir).expect("sub dir");
    let (window, app) = open_focused(cx, Config::default(), &note);

    cx.update_window(window, |_, window, cx| {
        app.update(cx, |app, cx| {
            app.set_vault_root(sandbox.root.to_path_buf(), cx);
            app.yank_node(note.clone(), false, cx);
            app.paste_node(dir.clone(), window, cx);
            app.paste_node(dir.clone(), window, cx);
        });
    })
    .expect("copy paste twice");
    frame(cx, window);

    assert_eq!(
        cx.read(|cx| app.read(cx).current_path().map(Path::to_path_buf)),
        Some(note),
        "Copy+Paste must not switch the open editor to the pasted copy"
    );
    let pasted: Vec<_> = std::fs::read_dir(&dir)
        .expect("read sub")
        .flatten()
        .collect();
    assert_eq!(
        pasted.len(),
        2,
        "Copy clipboard must survive pasting more than once"
    );
}

#[gpui::test]
fn quick_open_filters_and_opens_note(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("quick-open");
    std::fs::create_dir_all(sandbox.root.join("sub")).expect("create sub dir");
    let alpha = sandbox.seed_note("alpha.md", "# Alpha\n");
    let beta = sandbox.seed_note("sub/beta.md", "# Beta\n");
    let (window, app) = open_focused(cx, Config::default(), &alpha);

    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_vault_root(sandbox.root.to_path_buf(), cx);
        });
    })
    .expect("set vault");
    frame(cx, window);

    press(cx, window, "ctrl-p");
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    assert!(
        view.debug_bounds("quick-open").is_some(),
        "ctrl-p must open the Quick Switcher palette"
    );
    drop(view);

    type_text(cx, window, "beta");
    frame(cx, window);
    press(cx, window, "enter");
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    assert!(
        view.debug_bounds("quick-open").is_none(),
        "Enter must close the Quick Switcher"
    );
    drop(view);

    assert_eq!(
        cx.read(|cx| app.read(cx).current_path().map(Path::to_path_buf)),
        Some(beta),
        "Quick Switcher must open the matching note"
    );
}

#[gpui::test]
fn non_vim_find_and_vim_guard(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("find-bar");
    let note = sandbox.seed_note("note.md", "Alpha beta\nBeta gamma\n");
    let mut config = Config::default();
    config.editor.vim = false;
    let (window, app) = open_focused(cx, config, &note);

    press(cx, window, "ctrl-f");
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    assert!(
        view.debug_bounds("find-bar").is_some(),
        "ctrl-f must open the find bar when Vim is off"
    );
    drop(view);

    type_text(cx, window, "beta");
    frame(cx, window);

    let selected = cx.read(|cx| app.read(cx).editor_state().read(cx).selected_range());
    assert_eq!(selected, 6..10, "find must select the first match");

    press(cx, window, "enter");
    frame(cx, window);
    let selected_next = cx.read(|cx| app.read(cx).editor_state().read(cx).selected_range());
    assert_eq!(selected_next, 11..15, "enter must jump to the next match");

    press(cx, window, "escape");
    frame(cx, window);
    let mut view = VisualTestContext::from_window(window, cx);
    assert!(
        view.debug_bounds("find-bar").is_none(),
        "escape must close the find bar"
    );
    drop(view);

    // When Vim is enabled, Ctrl+F must not open the modal find bar (`/` is used).
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| app.set_vim(true, cx));
    })
    .expect("enable vim");
    frame(cx, window);

    press(cx, window, "ctrl-f");
    frame(cx, window);
    let mut view = VisualTestContext::from_window(window, cx);
    assert!(
        view.debug_bounds("find-bar").is_none(),
        "ctrl-f must not open the find bar in Vim mode"
    );
    drop(view);
}

#[gpui::test]
fn non_vim_vault_search_opens_matching_note(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("vault-search");
    let alpha = sandbox.seed_note("alpha.md", "First note\n");
    let beta = sandbox.seed_note("beta.md", "Needle inside beta\n");
    let mut config = Config::default();
    config.editor.vim = false;
    let (window, app) = open_focused(cx, config, &alpha);

    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_vault_root(sandbox.root.to_path_buf(), cx);
        });
    })
    .expect("set vault");
    frame(cx, window);

    press(cx, window, "ctrl-shift-f");
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    assert!(
        view.debug_bounds("vault-search").is_some(),
        "ctrl-shift-f must open vault search when Vim is off"
    );
    drop(view);

    type_text(cx, window, "needle");
    frame(cx, window);
    press(cx, window, "enter");
    frame(cx, window);

    assert_eq!(
        cx.read(|cx| app.read(cx).current_path().map(Path::to_path_buf)),
        Some(beta),
        "vault search must open the matching note"
    );
}

#[gpui::test]
fn non_vim_undo_redo_covers_formatting_and_checkboxes(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("non-vim-undo");
    let note = sandbox.seed_note("note.md", "- [ ] task\n");
    let mut config = Config::default();
    config.editor.vim = false;
    let (window, app) = open_focused(cx, config, &note);

    cx.update_window(window, |_, window, cx| {
        app.update(cx, |app, cx| app.toggle_task_checkbox(2, window, cx));
    })
    .expect("toggle checkbox");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "- [x] task\n");

    press(cx, window, "ctrl-z");
    frame(cx, window);
    assert_eq!(
        text_of(&app, cx),
        "- [ ] task\n",
        "ctrl-z must undo checkbox toggle in non-Vim mode"
    );

    press(cx, window, "ctrl-y");
    frame(cx, window);
    assert_eq!(
        text_of(&app, cx),
        "- [x] task\n",
        "ctrl-y must redo checkbox toggle in non-Vim mode"
    );
}

#[gpui::test]
fn vim_search_backspace_deletes_reliably_and_exits_on_empty(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("vim-search-backspace");
    let note = sandbox.seed_note("note.md", "WASM and wasm\n");
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);
    frame(cx, window);

    press(cx, window, "/");
    frame(cx, window);
    assert_eq!(vim_mode(&app, cx), VimMode::Command);
    type_text(cx, window, "WAA");
    frame(cx, window);
    assert_eq!(command_line(&app, cx).as_deref(), Some("/WAA"));

    press(cx, window, "backspace");
    frame(cx, window);
    assert_eq!(
        command_line(&app, cx).as_deref(),
        Some("/WA"),
        "first backspace must delete the last character"
    );

    press(cx, window, "backspace");
    frame(cx, window);
    assert_eq!(
        command_line(&app, cx).as_deref(),
        Some("/W"),
        "second backspace must delete the next character"
    );

    press(cx, window, "backspace");
    frame(cx, window);
    assert_eq!(command_line(&app, cx).as_deref(), Some("/"));

    press(cx, window, "backspace");
    frame(cx, window);
    assert_eq!(
        vim_mode(&app, cx),
        VimMode::Normal,
        "backspace on an empty `/` line must exit command mode"
    );
    assert_eq!(command_line(&app, cx), None);
}

#[gpui::test]
fn vim_search_highlights_all_matches_steps_with_n_and_clears_with_noh(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("vim-search-hl");
    let note = sandbox.seed_note("note.md", "alpha beta alpha gamma alpha\n");
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);
    frame(cx, window);

    press(cx, window, "/");
    type_text(cx, window, "alpha");
    frame(cx, window);

    let live = cx.read(|cx| app.read(cx).find_highlight().map(|(m, cur)| (m.len(), cur)));
    assert_eq!(
        live,
        Some((3, 0)),
        "typing in `/` must highlight all 3 matches live"
    );

    press(cx, window, "enter");
    frame(cx, window);
    assert_eq!(vim_mode(&app, cx), VimMode::Normal);
    assert_eq!(vim_caret(&app, cx), Some(11), "Enter jumps to match #2");
    assert_eq!(
        cx.read(|cx| app.read(cx).find_query(cx)),
        Some(("alpha".to_owned(), 1)),
        "active match index must be 1 for preview and editor highlight"
    );

    press(cx, window, "n");
    frame(cx, window);
    assert_eq!(vim_caret(&app, cx), Some(23), "`n` jumps to match #3");

    press(cx, window, "n");
    frame(cx, window);
    assert_eq!(vim_caret(&app, cx), Some(0), "`n` wraps around to match #1");

    press(cx, window, "N");
    frame(cx, window);
    assert_eq!(
        vim_caret(&app, cx),
        Some(23),
        "`N` wraps backward to match #3"
    );

    press(cx, window, ":");
    type_text(cx, window, "noh");
    press(cx, window, "enter");
    frame(cx, window);
    assert!(
        cx.read(|cx| app.read(cx).find_highlight().is_none()),
        "`:noh` must clear Vim search highlights"
    );
    assert!(
        cx.read(|cx| app.read(cx).find_query(cx).is_none()),
        "`:noh` must clear preview search query"
    );
}

#[gpui::test]
fn vim_search_works_in_read_mode(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("vim-read-search");
    let note = sandbox.seed_note("note.md", "alpha beta alpha\n");
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &note);
    frame(cx, window);

    // Switch to READ mode via `set_mode` (the same path as clicking READ).
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Preview, cx)
        });
    })
    .expect("switch to preview");
    frame(cx, window);
    frame(cx, window);

    press(cx, window, "/");
    frame(cx, window);
    assert_eq!(
        vim_mode(&app, cx),
        VimMode::Command,
        "`/` must open Vim search in READ mode after switching from EDIT"
    );
    type_text(cx, window, "alpha");
    frame(cx, window);
    assert_eq!(command_line(&app, cx).as_deref(), Some("/alpha"));

    press(cx, window, "enter");
    frame(cx, window);
    assert_eq!(vim_mode(&app, cx), VimMode::Normal);
    assert_eq!(
        cx.read(|cx| app.read(cx).find_query(cx)),
        Some(("alpha".to_owned(), 1)),
        "READ mode search must highlight matches"
    );

    press(cx, window, "n");
    frame(cx, window);
    assert_eq!(
        cx.read(|cx| app.read(cx).find_query(cx)),
        Some(("alpha".to_owned(), 0)),
        "`n` must step matches in READ mode"
    );

    press(cx, window, ":");
    type_text(cx, window, "noh");
    press(cx, window, "enter");
    frame(cx, window);
    assert!(
        cx.read(|cx| app.read(cx).find_query(cx).is_none()),
        "`:noh` must clear highlights in READ mode"
    );
}

#[gpui::test]
fn vim_global_search_via_space_slash_and_grep(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("vim-global-search");
    let alpha = sandbox.seed_note("alpha.md", "first note\n");
    let beta = sandbox.seed_note("beta.md", "second note with needle inside\n");
    let mut config = Config::default();
    config.editor.vim = true;
    let (window, app) = open_focused(cx, config, &alpha);
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_vault_root(sandbox.root.to_path_buf(), cx);
        });
    })
    .expect("set vault");
    frame(cx, window);

    // `Space /` in EDIT mode opens vault search.
    press(cx, window, "space");
    press(cx, window, "/");
    frame(cx, window);
    let mut view = VisualTestContext::from_window(window, cx);
    assert!(
        view.debug_bounds("vault-search").is_some(),
        "`Space /` must open vault search in Vim EDIT mode"
    );
    drop(view);

    press(cx, window, "escape");
    frame(cx, window);

    // `:grep needle` pre-fills the query and Enter opens the matching note.
    press(cx, window, ":");
    type_text(cx, window, "grep needle");
    press(cx, window, "enter");
    frame(cx, window);
    press(cx, window, "enter");
    frame(cx, window);
    assert_eq!(
        cx.read(|cx| app.read(cx).current_path().map(Path::to_path_buf)),
        Some(beta),
        "`:grep needle` must open the matching note"
    );

    // `Space /` also works in READ mode.
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Preview, cx)
        });
    })
    .expect("switch to preview");
    frame(cx, window);
    frame(cx, window);

    press(cx, window, "space");
    press(cx, window, "/");
    frame(cx, window);
    let mut view = VisualTestContext::from_window(window, cx);
    assert!(
        view.debug_bounds("vault-search").is_some(),
        "`Space /` must open vault search in Vim READ mode"
    );
    drop(view);
}

#[gpui::test]
fn live_preview_is_default_in_edit_mode_and_syncs_edits_format_and_undo(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("live-preview-edit");
    let original = "# Title\n\nhello\n";
    let note = sandbox.seed_note("note.md", original);
    let (window, app) = open_focused(cx, Config::default(), &note);

    // Switch to Edit mode: default config uses `tuff-live` Live Preview.
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Edit, cx);
        });
    })
    .expect("switch to edit");
    frame(cx, window);

    assert!(
        cx.read(|cx| app.read(cx).uses_live_editor()),
        "Live Preview must be the default editor in Edit mode when Vim is off"
    );
    let mut view = VisualTestContext::from_window(window, cx);
    assert!(
        view.debug_bounds("live-editor-view").is_some(),
        "live-editor-view must be rendered in Edit mode"
    );
    drop(view);

    // Edit through LiveEditorState and verify MdPad::content() updates.
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.live_editor_state().update(cx, |live, cx| {
                live.move_doc_end(false, cx);
                live.insert_text("world", cx);
            });
        });
    })
    .expect("type in live editor");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "# Title\n\nhello\nworld");
    assert!(cx.read(|cx| app.read(cx).is_dirty()));

    // Apply Bold formatting inside Live Preview on "world".
    let world_start = text_of(&app, cx).find("world").unwrap();
    cx.update_window(window, |_, window, cx| {
        app.update(cx, |app, cx| {
            app.live_editor_state().update(cx, |live, cx| {
                live.set_selected_range(world_start..(world_start + 5), cx);
            });
            app.format(mdpad_core::format::FormatAction::Bold, window, cx);
        });
    })
    .expect("format bold in live editor");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "# Title\n\nhello\n**world**");

    // Non-Vim Undo / Redo round-trip in Live Preview.
    cx.update_window(window, |_, window, cx| {
        app.update(cx, |app, cx| app.undo_non_vim(window, cx));
    })
    .expect("undo in live editor");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "# Title\n\nhello\nworld");

    cx.update_window(window, |_, window, cx| {
        app.update(cx, |app, cx| app.redo_non_vim(window, cx));
    })
    .expect("redo in live editor");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "# Title\n\nhello\n**world**");

    // Switching Edit -> Split flushes content back to TextareaState.
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Split, cx);
        });
    })
    .expect("switch to split");
    frame(cx, window);
    assert!(!cx.read(|cx| app.read(cx).uses_live_editor()));
    let ta_text = cx.read(|cx| app.read(cx).editor_state().read(cx).value().to_string());
    assert_eq!(ta_text, "# Title\n\nhello\n**world**");

    // Reveal policy & live_preview persist to config.toml.
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_live_reveal(mdpad_core::config::LiveReveal::Line, cx);
            app.set_live_preview(false, cx);
        });
    })
    .expect("update live preview config");
    let reloaded = Config::load();
    assert_eq!(
        reloaded.editor.live_reveal,
        mdpad_core::config::LiveReveal::Line
    );
    assert!(!reloaded.editor.live_preview);
}

#[gpui::test]
fn live_preview_works_with_vim_in_edit_mode(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("live-preview-vim");
    let original = "# Title\nalpha beta\ngamma delta\n";
    let note = sandbox.seed_note("note.md", original);
    let mut config = Config::default();
    config.editor.vim = true;
    config.editor.live_preview = true;
    let (window, app) = open_focused(cx, config, &note);

    // Switch to Edit mode with Vim enabled: Live Preview MUST stay active.
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Edit, cx);
        });
    })
    .expect("switch to edit");
    frame(cx, window);
    frame(cx, window);

    assert!(cx.read(|cx| app.read(cx).uses_live_editor()));
    assert_eq!(
        cx.read(|cx| app.read(cx).vim_mode()),
        mdpad_core::app::VimMode::Normal
    );
    assert!(
        cx.read(|cx| app
            .read(cx)
            .live_editor_state()
            .read(cx)
            .theme()
            .block_cursor),
        "Normal mode in Live Preview must render a block cursor"
    );
    let mut view = VisualTestContext::from_window(window, cx);
    assert!(
        view.debug_bounds("live-editor-view").is_some(),
        "live-editor-view must be rendered in Edit mode with Vim"
    );
    drop(view);

    // `j` moves to line 1 and latches `has_been_focused`.
    press(cx, window, "j");
    frame(cx, window);
    assert!(cx.read(|cx| app.read(cx).live_editor_state().read(cx).has_been_focused()));
    let cursor = cx.read(|cx| app.read(cx).live_editor_state().read(cx).cursor());
    assert_eq!(cursor, "# Title\n".len());

    // `i` -> INSERT (block cursor off) -> type -> Esc -> NORMAL (block cursor on).
    press(cx, window, "i");
    frame(cx, window);
    assert_eq!(
        cx.read(|cx| app.read(cx).vim_mode()),
        mdpad_core::app::VimMode::Insert
    );
    assert!(!cx.read(|cx| app
        .read(cx)
        .live_editor_state()
        .read(cx)
        .theme()
        .block_cursor));
    type_text(cx, window, "X");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "# Title\nXalpha beta\ngamma delta\n");
    press(cx, window, "escape");
    frame(cx, window);
    assert_eq!(
        cx.read(|cx| app.read(cx).vim_mode()),
        mdpad_core::app::VimMode::Normal
    );
    assert!(cx.read(|cx| app
        .read(cx)
        .live_editor_state()
        .read(cx)
        .theme()
        .block_cursor));

    // `u` undoes, `ctrl-r` redoes.
    press(cx, window, "u");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), original);
    press(cx, window, "ctrl-r");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "# Title\nXalpha beta\ngamma delta\n");

    // `v` + `l` + `y` copies two chars; `d` in VisualLine (`V`) deletes line 1.
    press(cx, window, "v");
    press(cx, window, "l");
    frame(cx, window);
    assert_eq!(
        cx.read(|cx| app.read(cx).vim_mode()),
        mdpad_core::app::VimMode::Visual
    );
    press(cx, window, "y");
    frame(cx, window);
    assert_eq!(
        cx.read(|cx| app.read(cx).vim_mode()),
        mdpad_core::app::VimMode::Normal
    );

    press(cx, window, "V");
    press(cx, window, "d");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "# Title\ngamma delta\n");

    // `/` search populates live_editor search highlights; `:noh` clears them.
    press(cx, window, "/");
    type_text(cx, window, "gamma");
    press(cx, window, "enter");
    frame(cx, window);
    assert_eq!(
        cx.read(|cx| app
            .read(cx)
            .live_editor_state()
            .read(cx)
            .search_matches()
            .len()),
        1
    );
    press(cx, window, ":");
    type_text(cx, window, "noh");
    press(cx, window, "enter");
    frame(cx, window);
    assert!(cx.read(|cx| app
        .read(cx)
        .live_editor_state()
        .read(cx)
        .search_matches()
        .is_empty()));

    // Switching Edit -> Split flushes latest text to TextareaState.
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Split, cx);
        });
    })
    .expect("switch to split");
    frame(cx, window);
    assert!(!cx.read(|cx| app.read(cx).uses_live_editor()));
    let ta_text = cx.read(|cx| app.read(cx).editor_state().read(cx).value().to_string());
    assert_eq!(ta_text, "# Title\ngamma delta\n");
}

#[gpui::test]
fn live_preview_renders_image_widget_and_opens_wikilink(cx: &mut TestAppContext) {
    // Valid minimal 1x1 transparent PNG.
    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let sandbox = Sandbox::new("live-preview-widgets");
    std::fs::write(sandbox.root.join("pic.png"), TINY_PNG).expect("write png");
    let alpha = sandbox.seed_note("alpha.md", "![pic](pic.png)\n\nSee [[beta]]\n");
    let beta = sandbox.seed_note("beta.md", "# Beta note\n");

    let mut config = Config::default();
    config.editor.live_preview = true;
    let (window, app) = open_focused(cx, config, &alpha);

    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_vault_root(sandbox.root.to_path_buf(), cx);
            app.set_mode(mdpad_core::store::ViewMode::Edit, cx);
        });
    })
    .expect("setup live preview vault");
    frame(cx, window);
    frame(cx, window);

    // Local image widget renders beneath the image line.
    let mut view = VisualTestContext::from_window(window, cx);
    let img_bounds = view.debug_bounds("live-image-widget");
    assert!(
        img_bounds.is_some_and(|b| b.size.height > px(8.) && b.size.width > px(8.)),
        "live-image-widget must render with non-zero bounds, got {img_bounds:?}"
    );
    drop(view);

    // Image dimension parser handles the PNG header accurately.
    assert_eq!(
        mdpad_core::images::local_image_dimensions("pic.png", Some(&sandbox.root), None),
        Some((1, 1))
    );

    // Wikilink target resolves to beta.md and LinkClicked opens it.
    let resolved = cx.read(|cx| {
        app.read(cx)
            .vault()
            .and_then(|v| v.find_note_by_wikilink("beta"))
    });
    assert_eq!(resolved, Some(beta.clone()));

    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.live_editor_state().update(cx, |_, cx| {
                cx.emit(tuff_live::LiveEvent::LinkClicked {
                    url: "beta".to_owned(),
                    is_wikilink: true,
                });
            });
        });
    })
    .expect("emit wikilink click");
    frame(cx, window);
    frame(cx, window);

    assert_eq!(
        cx.read(|cx| app.read(cx).current_path().map(Path::to_path_buf)),
        Some(beta),
        "emitting LinkClicked for [[beta]] must open beta.md"
    );
}

#[gpui::test]
fn live_preview_shortcuts_and_inline_svg_widget(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("live-preview-svg-shortcuts");
    let note = sandbox.seed_note(
        "note.md",
        "<svg width=\"64\" height=\"32\"><rect width=\"64\" height=\"32\"/></svg>\n\nBody\n",
    );
    let mut config = Config::default();
    config.editor.vim = true;
    config.editor.live_preview = true;
    let (window, app) = open_focused(cx, config, &note);

    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Edit, cx);
        });
    })
    .expect("switch to edit");
    frame(cx, window);
    frame(cx, window);

    // Inline `<svg>` renders natively in Live Preview.
    let mut view = VisualTestContext::from_window(window, cx);
    let svg_bounds = view.debug_bounds("live-svg-widget");
    assert!(
        svg_bounds.is_some_and(|b| b.size.width > px(16.) && b.size.height > px(16.)),
        "live-svg-widget must render with non-zero bounds, got {svg_bounds:?}"
    );
    drop(view);

    // Ctrl+Shift+E toggles Live Preview <-> Source Mode.
    assert!(cx.read(|cx| app.read(cx).uses_live_editor()));
    press(cx, window, "ctrl-shift-e");
    frame(cx, window);
    assert!(!cx.read(|cx| app.read(cx).uses_live_editor()));
    press(cx, window, "ctrl-shift-e");
    frame(cx, window);
    assert!(cx.read(|cx| app.read(cx).uses_live_editor()));

    // In Vim Normal mode, `Space E` and `Space l` toggle Live Preview.
    press(cx, window, "space");
    press(cx, window, "E");
    frame(cx, window);
    assert!(!cx.read(|cx| app.read(cx).uses_live_editor()));
    press(cx, window, "space");
    press(cx, window, "l");
    frame(cx, window);
    assert!(cx.read(|cx| app.read(cx).uses_live_editor()));

    // `Ctrl+E` and `Space e` still toggle the sidebar.
    let sidebar_before = cx.read(|cx| app.read(cx).sidebar_open());
    press(cx, window, "ctrl-e");
    frame(cx, window);
    assert_ne!(cx.read(|cx| app.read(cx).sidebar_open()), sidebar_before);
}

#[gpui::test]
fn live_editor_margin_drag_selects_text(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("live-margin-drag");
    let text = "First line of text\nSecond line of text\nThird line of text\n";
    let note = sandbox.seed_note("note.md", text);
    let mut config = Config::default();
    config.editor.live_preview = true;
    config.layout.content_align = "center".to_owned();
    config.layout.preview_max_width = 500.0;
    let (window, app) = open_focused(cx, config, &note);
    cx.simulate_window_resize(window, size(px(1400.), px(800.)));
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Edit, cx);
        });
    })
    .expect("switch to edit");
    frame(cx, window);
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    let pane = view.debug_bounds("editor-pane").expect("editor-pane drawn");
    let col = view
        .debug_bounds("editor-column")
        .expect("editor-column drawn");
    assert!(
        col.left() > pane.left() + px(50.),
        "centered column must leave a left margin: pane={pane:?}, col={col:?}"
    );
    drop(view);

    let (line0_y, line1_y) = cx.read(|cx| {
        let state = app.read(cx).live_editor_state().read(cx);
        let geom = state.geometry_cache();
        let geom = geom.borrow();
        let g0 = geom.get(&0).expect("line 0 painted");
        let g1 = geom.get(&1).expect("line 1 painted");
        (g0.bounds.center().y, g1.bounds.center().y)
    });

    let margin_x = pane.left() + px(10.);
    let mut view = VisualTestContext::from_window(window, cx);
    view.simulate_mouse_down(
        gpui::point(margin_x, line0_y),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    view.simulate_mouse_move(
        gpui::point(margin_x + px(400.), line1_y),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    view.simulate_mouse_up(
        gpui::point(margin_x + px(400.), line1_y),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    drop(view);
    frame(cx, window);

    let sel = cx.read(|cx| app.read(cx).live_editor_state().read(cx).selected_range());
    let second_start = text.find("Second").expect("second line start");
    assert!(
        !sel.is_empty() && sel.start < second_start && sel.end > second_start,
        "margin drag should select from line 0 into line 1, got {sel:?} ({:?})",
        &text[sel.clone()]
    );
}

#[gpui::test]
fn toolbar_new_tools_and_live_controls(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("toolbar-live-controls");
    let note = sandbox.seed_note("note.md", "hello\n");
    let mut config = Config::default();
    config.editor.live_preview = true;
    config.editor.live_reveal = mdpad_core::config::LiveReveal::Span;
    let (window, app) = open_focused(cx, config, &note);
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Edit, cx);
        });
    })
    .expect("switch to edit");
    frame(cx, window);
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    let toolbar = view.debug_bounds("toolbar").expect("toolbar drawn");
    let live_toggle = view
        .debug_bounds("toolbar-live-toggle")
        .expect("toolbar-live-toggle drawn");
    let reveal_cycle = view
        .debug_bounds("toolbar-reveal-cycle")
        .expect("toolbar-reveal-cycle drawn");
    drop(view);

    assert!(
        (toolbar.size.height.as_f32() - 40.0).abs() < 0.5,
        "toolbar height changed: {toolbar:?}"
    );
    for (name, b) in [
        ("toolbar-live-toggle", live_toggle),
        ("toolbar-reveal-cycle", reveal_cycle),
    ] {
        assert!(
            b.left() >= toolbar.left() - px(0.5)
                && b.right() <= toolbar.right() + px(0.5)
                && b.top() >= toolbar.top() - px(0.5)
                && b.bottom() <= toolbar.bottom() + px(0.5),
            "{name} outside toolbar: {b:?} not in {toolbar:?}"
        );
    }

    // Apply each new FormatAction in Live Preview mode.
    for (action, expected) in [
        (mdpad_core::format::FormatAction::Strikethrough, "~~~~"),
        (mdpad_core::format::FormatAction::Highlight, "===="),
        (mdpad_core::format::FormatAction::TaskList, "- [ ] "),
        (mdpad_core::format::FormatAction::Wikilink, "[[заметка]]"),
        (mdpad_core::format::FormatAction::Callout, "> [!NOTE]"),
        (mdpad_core::format::FormatAction::Table, "| Заголовок 1 |"),
        (mdpad_core::format::FormatAction::Math, "$Заголовок 1$"),
    ] {
        cx.update_window(window, |_, window, cx| {
            app.update(cx, |app, cx| {
                app.format(action, window, cx);
            });
        })
        .expect("apply format action");
        frame(cx, window);
        let content = cx.read(|cx| app.read(cx).content().to_owned());
        assert!(
            content.contains(expected),
            "action {action:?} did not insert {expected:?} into {content:?}"
        );
    }

    // Cycle LiveReveal: Span -> Line -> Raw -> Span.
    for next in [
        mdpad_core::config::LiveReveal::Line,
        mdpad_core::config::LiveReveal::Raw,
        mdpad_core::config::LiveReveal::Span,
    ] {
        cx.update_window(window, |_, _, cx| {
            app.update(cx, |app, cx| {
                app.set_live_reveal(next, cx);
            });
        })
        .expect("set live reveal");
        frame(cx, window);
        assert_eq!(cx.read(|cx| app.read(cx).config().editor.live_reveal), next);
    }
}

#[gpui::test]
fn live_editor_left_layout_respects_padding(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("live-left-padding");
    let note = sandbox.seed_note("note.md", "Hello world\n");
    let mut config = Config::default();
    config.editor.live_preview = true;
    config.layout.content_align = "left".to_owned();
    config.layout.editor_padding = 16.0;
    let (window, app) = open_focused(cx, config, &note);
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Edit, cx);
        });
    })
    .expect("switch to edit");
    frame(cx, window);
    frame(cx, window);

    let mut view = VisualTestContext::from_window(window, cx);
    let pane = view.debug_bounds("editor-pane").expect("editor-pane drawn");
    let col = view
        .debug_bounds("editor-column")
        .expect("editor-column drawn");
    drop(view);

    let text_x = cx.read(|cx| {
        let state = app.read(cx).live_editor_state().read(cx);
        let geom = state.geometry_cache();
        let geom = geom.borrow();
        let g = geom.get(&0).expect("line 0 painted");
        g.text_origin.x.as_f32()
    });
    assert!(
        (text_x - col.left().as_f32()).abs() <= 1.0,
        "line 0 text_x={text_x} should match editor-column left={}",
        col.left().as_f32()
    );
    assert!(
        text_x >= pane.left().as_f32() + 15.0,
        "left layout must respect editor_padding: text_x={text_x}, pane.left={}",
        pane.left().as_f32()
    );
}

#[gpui::test]
fn vim_clipboard_works_in_live_preview_across_modes(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new("vim-clipboard-live");
    let note = sandbox.seed_note("note.md", "alpha\nbeta\ngamma\n");
    let mut config = Config::default();
    config.editor.vim = true;
    config.editor.live_preview = true;
    let (window, app) = open_focused(cx, config, &note);
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.set_mode(mdpad_core::store::ViewMode::Edit, cx);
        });
    })
    .expect("switch to edit");
    frame(cx, window);
    frame(cx, window);

    // 1. `yy` copies line to the OS clipboard.
    press(cx, window, "y");
    press(cx, window, "y");
    frame(cx, window);
    let clip = cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(
        clip.as_deref(),
        Some("alpha\n"),
        "yy must mirror to OS clipboard"
    );

    // 2. Internal `dd` + `p` still swaps lines without being broken by OS clipboard mirror.
    press(cx, window, "d");
    press(cx, window, "d");
    press(cx, window, "p");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), "beta\nalpha\ngamma\n");

    // 3. Updating OS clipboard externally makes `p` paste the new external text.
    cx.update(|cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("EXT".to_owned()));
    });
    press(cx, window, "g");
    press(cx, window, "g");
    press(cx, window, "p");
    frame(cx, window);
    assert!(
        text_of(&app, cx).starts_with("EXT"),
        "p must detect external clipboard update: {:?}",
        text_of(&app, cx)
    );

    // 4. `"+p` in Visual mode replaces the selection with OS clipboard text.
    cx.update(|cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("REPLACED".to_owned()));
    });
    press(cx, window, "g");
    press(cx, window, "g");
    press(cx, window, "v");
    press(cx, window, "l");
    press(cx, window, "l");
    press(cx, window, "\"");
    press(cx, window, "+");
    press(cx, window, "p");
    frame(cx, window);
    assert!(
        text_of(&app, cx).starts_with("REPLACED"),
        "\"+p in Visual mode must replace selection with OS clipboard: {:?}",
        text_of(&app, cx)
    );
    assert_eq!(vim_mode(&app, cx), VimMode::Normal);

    // 5. `Ctrl+Shift+V` in Normal mode pastes from OS clipboard.
    cx.update(|cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("CSV!".to_owned()));
    });
    press(cx, window, "ctrl-shift-v");
    frame(cx, window);
    assert!(
        text_of(&app, cx).starts_with("CSV!"),
        "Ctrl+Shift+V in Normal mode must paste OS clipboard: {:?}",
        text_of(&app, cx)
    );

    // 6. `Ctrl+V` in Insert mode pastes from OS clipboard and `u` undoes it.
    let before_insert = text_of(&app, cx);
    cx.update(|cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("INS!".to_owned()));
    });
    press(cx, window, "i");
    press(cx, window, "ctrl-v");
    frame(cx, window);
    assert!(
        text_of(&app, cx).contains("INS!"),
        "Ctrl+V in Insert mode must paste OS clipboard: {:?}",
        text_of(&app, cx)
    );
    press(cx, window, "escape");
    press(cx, window, "u");
    frame(cx, window);
    assert_eq!(text_of(&app, cx), before_insert);

    // 7. `Ctrl+C` in Visual mode copies the selection to the OS clipboard.
    press(cx, window, "g");
    press(cx, window, "g");
    press(cx, window, "v");
    press(cx, window, "l");
    press(cx, window, "l");
    press(cx, window, "ctrl-c");
    frame(cx, window);
    let copied = cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("CSV"));
}
