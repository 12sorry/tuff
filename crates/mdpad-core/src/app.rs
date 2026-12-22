use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::TextSelectionLayer;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::component::theme::Theme;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::CursorStyle;
use gpui_kit::*;

use crate::config::Config;
use crate::format::{self, FormatAction};
use crate::module::{self, ModuleBuilder, Registry, Slot};
use crate::reload::ConfigReload;
use crate::store::{Draft, DraftWriter, ViewMode};
use crate::theme::{self, ThemeKind, Tokens};
use crate::vault::{self, Vault};
use crate::vault_ops::VaultOps;
pub use crate::vim_state::VimMode;
use crate::vim_state::VimState;
use crate::watcher::VaultWatcher;

const WELCOME: &str = include_str!("welcome.md");
const TOAST_SECONDS: u64 = 2;
/// Width of the sidebar's drag strip (and of the matching gap in the header
/// row). It is real chrome between the panel and the editor, so the space
/// handed to the editor has to subtract it or the editor is 6 px too wide.
const RESIZER_WIDTH: f32 = 6.0;

gpui_kit::actions!(
    mdpad,
    [
        Save,
        SaveAs,
        OpenFile,
        OpenFolder,
        Bold,
        Italic,
        Link,
        ToggleTheme,
        ToggleSidebar,
        VimVisualLine,
        VimBlockVisual,
        VimPaste,
        VimBackspace,
        FocusSidebar,
        FocusEditor,
        ModeEdit,
        ModeSplit,
        ModePreview,
        ToggleLivePreview
    ]
);

#[derive(Clone, Debug)]
pub struct SidebarRow {
    pub path: std::path::PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub open: bool,
    pub depth: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MotionKind {
    Exclusive,
    Inclusive,
    Linewise,
}

#[derive(Clone, Debug)]
struct RenameState {
    path: PathBuf,
    is_dir: bool,
    input: Entity<InputState>,
}

struct QuickOpenState {
    input: Entity<InputState>,
    selected: usize,
    _subscription: Subscription,
}

struct FindState {
    input: Entity<InputState>,
    matches: Vec<(usize, usize)>,
    current: usize,
    _subscription: Subscription,
}

#[derive(Clone)]
struct VaultSearchHit {
    name: String,
    rel: String,
    path: PathBuf,
    line: usize,
    line_offset: usize,
    snippet: String,
}

struct VaultSearchState {
    input: Entity<InputState>,
    selected: usize,
    results: Vec<VaultSearchHit>,
    _subscription: Subscription,
}

/// What the in-app modal is asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    /// The open note changed on disk while the buffer had unsaved edits.
    Conflict,
    /// Delete a note or a folder, honouring `[vault] delete`.
    Delete,
}

/// The meaning of a modal button, independent of its wording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogAnswer {
    /// Conflict: write the buffer over the file. Delete: remove the node.
    Primary,
    /// Conflict only: replace the buffer with the file on disk.
    Secondary,
    /// Conflict only: pick another path with the native save dialog.
    SaveAs,
    /// Close the modal and change nothing.
    Cancel,
}

/// One button of the modal: its Russian label and the keys that stand for it.
///
/// The keys are part of the button rather than of a `match` in the key
/// handler, so the hint shown next to the label and the key that works cannot
/// drift apart.
#[derive(Clone, Copy, Debug)]
pub struct DialogButton {
    pub label: &'static str,
    pub keys: &'static [&'static str],
    pub answer: DialogAnswer,
}

const CONFLICT_BUTTONS: &[DialogButton] = &[
    DialogButton {
        label: "Перезаписать",
        keys: &["y"],
        answer: DialogAnswer::Primary,
    },
    DialogButton {
        label: "Перечитать",
        keys: &["n"],
        answer: DialogAnswer::Secondary,
    },
    DialogButton {
        label: "Сохранить как…",
        keys: &["s"],
        answer: DialogAnswer::SaveAs,
    },
    DialogButton {
        label: "Отмена",
        keys: &["escape", "esc"],
        answer: DialogAnswer::Cancel,
    },
];

const CONFLICT_BUTTONS_EN: &[DialogButton] = &[
    DialogButton {
        label: "Overwrite",
        keys: &["y"],
        answer: DialogAnswer::Primary,
    },
    DialogButton {
        label: "Reload",
        keys: &["n"],
        answer: DialogAnswer::Secondary,
    },
    DialogButton {
        label: "Save as…",
        keys: &["s"],
        answer: DialogAnswer::SaveAs,
    },
    DialogButton {
        label: "Cancel",
        keys: &["escape", "esc"],
        answer: DialogAnswer::Cancel,
    },
];

const DELETE_BUTTONS: &[DialogButton] = &[
    DialogButton {
        label: "Удалить",
        keys: &["y"],
        answer: DialogAnswer::Primary,
    },
    DialogButton {
        label: "Отмена",
        keys: &["n", "escape", "esc"],
        answer: DialogAnswer::Cancel,
    },
];

const DELETE_BUTTONS_EN: &[DialogButton] = &[
    DialogButton {
        label: "Delete",
        keys: &["y"],
        answer: DialogAnswer::Primary,
    },
    DialogButton {
        label: "Cancel",
        keys: &["n", "escape", "esc"],
        answer: DialogAnswer::Cancel,
    },
];

/// A question the kernel asks in its own window instead of a blocking native
/// dialog.
///
/// The two questions the kernel owns — "this note changed on disk, what do I
/// do with my edits" (raised from autosave) and "delete this node" — used to
/// be `rfd::MessageDialog` calls: they froze the whole window for as long as
/// the question was on screen. Both are decisions about kernel state, so they
/// render from `MdPad::render` like everything else, and the keys are read in
/// the root's capture handler.
///
/// The five `rfd::FileDialog` pickers stay native on purpose: GTK drives them
/// from its own main loop, and nothing in this process can be tested against
/// them headless.
pub struct Dialog {
    kind: DialogKind,
    title: &'static str,
    message: String,
    /// Node a delete answer applies to; `None` for a conflict.
    node: Option<DeleteTarget>,
}

/// The node a delete question is about, with the trash decision the question
/// already showed, so the answer acts on what the user read.
struct DeleteTarget {
    path: PathBuf,
    is_dir: bool,
    trash: bool,
}

impl Dialog {
    pub fn kind(&self) -> DialogKind {
        self.kind
    }

    pub fn title(&self) -> &str {
        self.title
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn buttons(&self) -> &'static [DialogButton] {
        self.buttons_for(crate::i18n::Lang::Ru)
    }

    pub fn buttons_for(&self, lang: crate::i18n::Lang) -> &'static [DialogButton] {
        match (self.kind, lang) {
            (DialogKind::Conflict, crate::i18n::Lang::Ru) => CONFLICT_BUTTONS,
            (DialogKind::Conflict, crate::i18n::Lang::En) => CONFLICT_BUTTONS_EN,
            (DialogKind::Delete, crate::i18n::Lang::Ru) => DELETE_BUTTONS,
            (DialogKind::Delete, crate::i18n::Lang::En) => DELETE_BUTTONS_EN,
        }
    }

    /// The answer a key stands for; `None` leaves the question on screen.
    fn answer_for_key(&self, key: &str) -> Option<DialogAnswer> {
        // Escape closes any question, whatever its buttons say, so a modal can
        // never trap the window.
        if key.eq_ignore_ascii_case("escape") || key.eq_ignore_ascii_case("esc") {
            return Some(DialogAnswer::Cancel);
        }
        self.buttons()
            .iter()
            .find(|button| button.keys.iter().any(|own| own.eq_ignore_ascii_case(key)))
            .map(|button| button.answer)
    }

    /// `Y`, `N`, `Esc` — what the key hint next to the label shows.
    fn key_hint(button: &DialogButton) -> String {
        button
            .keys
            .iter()
            .map(|key| match key.to_ascii_lowercase().as_str() {
                "escape" | "esc" => "Esc".to_owned(),
                other => other.to_ascii_uppercase(),
            })
            .collect::<Vec<_>>()
            .join("/")
    }
}

/// Counts the status bar shows for the open note. See
/// [`MdPad::document_stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DocumentStats {
    pub words: usize,
    pub chars: usize,
    pub lines: usize,
}

/// FNV-1a over the buffer: cheap enough to guard the cached counts, and it
/// changes on every edit that keeps the length the same.
pub fn text_hash(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub struct MdPad {
    focus: FocusHandle,
    pub(crate) editor: Entity<TextareaState>,
    pub(crate) live_editor: Entity<tuff_live::LiveEditorState>,
    pub(crate) textarea_stale: bool,
    syncing_textarea: bool,
    pending_open_note: Option<PathBuf>,
    pub(crate) content: String,
    saved: String,
    /// Stamp of the open note as we last read or wrote it.
    file_stamp: Option<crate::fsx::Stamp>,
    /// Set when the note changed on disk and autosave refused to overwrite it.
    conflict: bool,
    /// The conflict was already put on screen and dismissed with "Отмена":
    /// autosave keeps refusing, but the question is not raised again for the
    /// same conflict. Cleared whenever the conflict is resolved.
    conflict_asked: bool,
    /// The question the in-app modal is showing, if any. Rendered from
    /// `render`, answered by keys or clicks — never a blocking native dialog.
    dialog: Option<Dialog>,
    name: String,
    mode: ViewMode,
    kind: ThemeKind,
    pub(crate) vault_ops: VaultOps,
    /// Recursive watch on the vault root. `None` without a vault, and when the
    /// platform refused the watch — manual refresh (`R`, the sidebar button)
    /// is always there as well.
    watcher: Option<std::sync::Arc<VaultWatcher>>,
    /// Task that drains the watcher on the UI thread; dropping it cancels the
    /// drain, dropping the watcher stops the watch.
    watcher_task: Option<Task<()>>,
    sidebar_open: bool,
    sidebar_focus: bool,
    sidebar_index: usize,
    sidebar_pending_g: bool,
    sidebar_scroll: UniformListScrollHandle,
    preview_scroll: ScrollHandle,
    editor_scrollbar: Rc<std::cell::RefCell<Option<gpui_kit::base::input::EditorScrollbarContext>>>,
    pending_preview_scroll_ratio: Option<(f32, u8)>,
    pending_editor_scroll_ratio: Option<(f32, u8)>,
    toast: Option<(String, Instant)>,
    pub(crate) dirty: bool,
    pub(crate) config: Config,
    /// The user's own `[ui]`/`[preview]`/`[layout]` values, before the active
    /// preset. `config` is the effective view; this is what `save_config`
    /// writes, so preset typography never lands in `config.toml` and a user
    /// edit survives the next save.
    pub(crate) user: Config,
    /// Everything re-read from config/theme files: overridden colours, the
    /// user's own surface styles, `layout.json`, icon overrides and the mtime
    /// stamp that decides when they are stale. See [`ConfigReload`].
    reload: ConfigReload,
    watch_started: bool,
    warnings: Vec<String>,
    modules: Registry,
    available_modules: Vec<(&'static str, &'static str)>,
    module_builder: ModuleBuilder,
    module_signature: String,
    markdown_enhancers: Vec<std::sync::Arc<dyn module::MarkdownEnhancer>>,
    parsed_keymap: ParsedKeyMap,
    settings_window: Option<WindowHandle<crate::settings::Settings>>,
    /// Width of the workspace slot as measured on the previous frame.
    measured_workspace: Option<f32>,
    sidebar_drag_width: Option<f32>,
    /// Bumped whenever the visible layout/theme changes; restarts the fade.
    transition: u64,
    rename: Option<RenameState>,
    rename_subscription: Option<Subscription>,
    quick_open: Option<QuickOpenState>,
    find: Option<FindState>,
    vault_search: Option<VaultSearchState>,
    suppress_typing_undo: bool,
    last_edit_undo_at: Option<Instant>,
    startup_focus: bool,
    autosave_since: Option<Instant>,
    /// First buffer change not on disk yet; `None` when the draft is current.
    draft_pending: Option<Instant>,
    /// When the draft was last handed to the writer, `None` before the first
    /// write.
    draft_written: Option<Instant>,
    /// A trailing-flush timer for `draft_pending` is already in flight.
    draft_flush_scheduled: bool,
    /// Serialises and writes the draft on the background executor; the UI
    /// thread only hands over a copy. See [`crate::store::DraftWriter`].
    draft_writer: DraftWriter,
    /// Handle to spawn the writer's pump without threading a `Context`
    /// through every `persist_draft` call site.
    executor: BackgroundExecutor,
    pub(crate) pending_space: bool,
    pub(crate) focus_pending: bool,
    window_app_id_set: bool,
    window_title: String,
    /// Mode, visual selection, pending key, count, registers, search, the
    /// command line, one-key prefixes, marks, dot repeat and undo history:
    /// window-free session state, see [`VimState`].
    pub(crate) vim: VimState,
    pub(crate) vim_replace_orig: Vec<(usize, Option<char>)>,
    /// Whether Vim search matches are currently highlighted (cleared by `:noh`).
    pub(crate) vim_search_hl: bool,
    /// Byte ranges of all matches for the active Vim search (confirmed or live `/`).
    pub(crate) vim_search_matches: Vec<(usize, usize)>,
    /// Index of the active match inside `vim_search_matches`.
    pub(crate) vim_search_current: usize,
    /// Last `(len, hash, stats)` of the buffer: several status modules ask for
    /// the counts on every frame, so the text is scanned once per change.
    /// Cached stats for the current buffer, keyed by `content_generation`.
    stats_cache: Option<(u64, DocumentStats)>,
    instance_id: u64,
    content_generation: u64,
    // Macros stay on `MdPad`: they hold `Keystroke`, a GPUI type.
    pub(crate) vim_macros: std::collections::HashMap<char, Vec<Keystroke>>,
    pub(crate) vim_recording: Option<(char, Vec<Keystroke>)>,
    pub(crate) vim_last_macro: Option<char>,
    pub(crate) vim_macro_depth: usize,
    /// Last text written to or read from the OS clipboard by `tuff`, used to
    /// detect external clipboard changes when pressing `p` in Normal mode
    /// without clobbering internal linewise/blockwise `dd` + `p` flows.
    pub(crate) last_clipboard_sync: Option<String>,
    /// Flush the newest draft when the platform quits; see `MdPad::new`.
    _quit_flush: Subscription,
    _subscription: Subscription,
    _live_subscription: Subscription,
}

impl Drop for MdPad {
    /// Last chance for the newest text: a window can be torn down without the
    /// platform quit path (tests, an embedding host), so teardown flushes too.
    ///
    /// `flush` waits for the write in flight and then writes whatever is newer,
    /// so it cannot leave older text behind it. It writes nothing when the
    /// queued draft is already on disk.
    fn drop(&mut self) {
        self.draft_writer.flush();
    }
}

impl MdPad {
    /// Build the app around the user's own [`Config`].
    ///
    /// `config` must be the user's file ([`Config::load_user`]), not the
    /// effective view: the active preset and the user's pinned fields are
    /// layered on top here. Passing [`Config::load`] would bake the preset's
    /// typography into the user's side of the split.
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        config: Config,
        theme_overrides: crate::theme::ThemeOverrides,
        module_builder: ModuleBuilder,
        available_modules: Vec<(&'static str, &'static str)>,
    ) -> Self {
        let user = config.clone();
        let mut config = config;
        // The caller hands over the user's own config; the active preset and
        // the pinned fields are layered on top here.
        config.apply_theme();
        let reload = ConfigReload::new(&mut config, theme_overrides);
        let draft = Draft::load();
        let modules = module_builder(&config);
        let module_signature = module::composition_signature(&config);
        let warnings = module::validate(&config, &modules);
        let kind = draft
            .as_ref()
            .map(|draft| draft.theme)
            .unwrap_or(ThemeKind::Light);

        let mut name = draft
            .as_ref()
            .map(|draft| draft.name.clone())
            .unwrap_or_else(|| "welcome.md".to_owned());
        let mut content = draft
            .as_ref()
            .map(|draft| draft.content.clone())
            .unwrap_or_else(|| WELCOME.to_owned());
        let mut path = draft
            .as_ref()
            .and_then(|draft| draft.path.as_ref())
            .map(PathBuf::from);
        let mode = draft
            .as_ref()
            .map(|draft| draft.mode)
            .unwrap_or(ViewMode::Split);
        let sidebar_open = draft
            .as_ref()
            .map(|draft| draft.sidebar_open)
            .unwrap_or(true);

        // A file passed on the command line wins over the restored draft.
        let mut cli_opened = false;
        if let Some(arg) = std::env::args_os().nth(1).map(PathBuf::from) {
            if arg.is_file() {
                if let Ok(text) = fs::read_to_string(&arg) {
                    content = text;
                    name = file_name(&arg);
                    path = Some(arg);
                    cli_opened = true;
                }
            }
        }

        let vault = draft
            .as_ref()
            .and_then(|draft| draft.vault.as_ref())
            .map(PathBuf::from)
            .filter(|root| root.is_dir())
            .map(|root| vault::scan(&root));

        let vim = config.editor.vim;
        let editor = cx.new(|cx| TextareaState::new(window, cx));
        if vim {
            editor.update(cx, |state, cx| state.set_readonly(true, cx));
        }
        editor.update(cx, |state, cx| state.set_value(content.clone(), window, cx));

        let subscription = cx.subscribe(
            &editor,
            |this, editor, event: &InputEvent, cx| match event {
                InputEvent::Change => this.sync_from_editor(editor, cx),
                InputEvent::PressEnter { .. } => this.vim_on_enter(cx),
                _ => {}
            },
        );

        let initial_reveal = config.editor.live_reveal.to_policy();
        let live_editor = cx.new(|cx| {
            let mut state = tuff_live::LiveEditorState::new(content.clone(), cx);
            state.set_reveal_policy(initial_reveal, cx);
            state.set_builtin_history(false);
            if vim {
                state.set_readonly(true);
            }
            state
        });
        let live_subscription = cx.subscribe(
            &live_editor,
            |this, live, event: &tuff_live::LiveEvent, cx| match event {
                tuff_live::LiveEvent::CheckboxToggled { .. } => {
                    // Force a clean undo snapshot boundary for the immediately following Change.
                    this.last_edit_undo_at = None;
                }
                tuff_live::LiveEvent::Change => this.sync_from_live_editor(live, cx),
                tuff_live::LiveEvent::CursorMoved => cx.notify(),
                tuff_live::LiveEvent::LinkClicked { url, is_wikilink } => {
                    this.handle_live_link_click(url, *is_wikilink, cx);
                }
            },
        );

        let focus = cx.focus_handle();
        let saved = if cli_opened {
            content.clone()
        } else {
            draft
                .as_ref()
                .map(|draft| draft.saved.clone())
                .unwrap_or_else(|| content.clone())
        };
        let dirty = content != saved;
        let file_stamp = path.as_ref().and_then(|path| crate::fsx::stamp(path));

        bind_user_keys(cx);
        let markdown_enhancers = module::markdown_enhancers(&modules);
        let parsed_keymap = ParsedKeyMap::from_config(&config, cx.platform_info().os);

        // Quit is the one exit that still has a window and a platform: the
        // newest draft is written here, before the executor goes away. `Drop`
        // covers teardown that never reaches the quit path.
        let quit_flush = cx.on_app_quit(|this, _cx| {
            if this.config.editor.autosave && this.dirty && !this.conflict {
                let _ = this.save_silently();
            }
            this.flush_draft();
            async {}
        });

        let editor_scrollbar: Rc<
            std::cell::RefCell<Option<gpui_kit::base::input::EditorScrollbarContext>>,
        > = Rc::new(std::cell::RefCell::new(None));
        {
            let slot = editor_scrollbar.clone();
            editor.update(cx, |state, _| {
                state.set_scrollbar_renderer(Some(Rc::new(move |ctx, _, _| {
                    *slot.borrow_mut() = Some(ctx);
                    div().into_any_element()
                })));
            });
        }
        let preview_scroll = ScrollHandle::new();
        let mut this = Self {
            focus: focus.clone(),
            editor,
            live_editor,
            textarea_stale: false,
            syncing_textarea: false,
            pending_open_note: None,
            content: content.clone(),
            saved,
            name,
            mode,
            kind,
            vault_ops: VaultOps::new(vault, path),
            watcher: None,
            watcher_task: None,
            sidebar_open,
            sidebar_focus: false,
            sidebar_index: 0,
            sidebar_pending_g: false,
            sidebar_scroll: UniformListScrollHandle::new(),
            preview_scroll,
            editor_scrollbar,
            pending_preview_scroll_ratio: None,
            pending_editor_scroll_ratio: None,
            toast: None,
            dirty,
            file_stamp,
            conflict: false,
            conflict_asked: false,
            dialog: None,
            config,
            user,
            reload,
            watch_started: false,
            warnings,
            modules,
            available_modules,
            module_builder,
            module_signature,
            markdown_enhancers,
            parsed_keymap,
            settings_window: None,
            measured_workspace: None,
            sidebar_drag_width: None,
            transition: 0,
            rename: None,
            rename_subscription: None,
            quick_open: None,
            find: None,
            vault_search: None,
            suppress_typing_undo: false,
            last_edit_undo_at: None,
            startup_focus: false,
            autosave_since: dirty.then(Instant::now),
            draft_pending: None,
            draft_written: None,
            draft_flush_scheduled: false,
            draft_writer: DraftWriter::new(),
            executor: cx.background_executor().clone(),
            pending_space: false,
            focus_pending: false,
            window_app_id_set: false,
            window_title: String::new(),
            vim: VimState::new(vim),
            vim_replace_orig: Vec::new(),
            vim_search_hl: false,
            vim_search_matches: Vec::new(),
            vim_search_current: 0,
            stats_cache: None,
            instance_id: {
                static NEXT_INSTANCE: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(1);
                NEXT_INSTANCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            },
            content_generation: 0,
            vim_macros: std::collections::HashMap::new(),
            vim_recording: None,
            vim_last_macro: None,
            vim_macro_depth: 0,
            last_clipboard_sync: None,
            _quit_flush: quit_flush,
            _subscription: subscription,
            _live_subscription: live_subscription,
        };

        this.sync_live_theme(cx);
        this.sync_live_widget_provider(cx);
        window.focus(&focus, cx);
        if let Some(root) = this.vault_ops.vault().map(|vault| vault.root.clone()) {
            this.watch_vault(&root, cx);
        }
        this
    }

    fn dirty(&self) -> bool {
        self.dirty && self.content != self.saved
    }

    pub fn available_modules(&self) -> &[(&'static str, &'static str)] {
        &self.available_modules
    }

    pub fn editor_state(&self) -> &Entity<TextareaState> {
        &self.editor
    }

    pub fn live_editor_state(&self) -> &Entity<tuff_live::LiveEditorState> {
        &self.live_editor
    }

    /// Whether `tuff-live` Live Preview currently backs the editor slot.
    pub fn uses_live_editor(&self) -> bool {
        self.mode == ViewMode::Edit && self.config.editor.live_preview
    }

    pub(crate) fn ed_value(&self, cx: &App) -> String {
        if self.uses_live_editor() {
            self.live_editor.read(cx).value().to_owned()
        } else {
            self.editor.read(cx).value().to_string()
        }
    }

    pub(crate) fn ed_selected_range(&self, cx: &App) -> std::ops::Range<usize> {
        if self.uses_live_editor() {
            self.live_editor.read(cx).selected_range()
        } else {
            self.editor.read(cx).selected_range()
        }
    }

    pub(crate) fn ed_is_selection_reversed(&self, cx: &App) -> bool {
        if self.uses_live_editor() {
            self.live_editor.read(cx).is_selection_reversed()
        } else {
            self.editor.read(cx).is_selection_reversed()
        }
    }

    pub(crate) fn ed_selected_text(&self, cx: &App) -> String {
        if self.uses_live_editor() {
            self.live_editor.read(cx).selected_text().to_owned()
        } else {
            self.editor.read(cx).selected_text().to_string()
        }
    }

    pub(crate) fn ed_set_selected_range(
        &mut self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.uses_live_editor() {
            self.live_editor
                .update(cx, |state, cx| state.set_selected_range(range, cx));
        } else {
            self.editor
                .update(cx, |state, cx| state.set_selected_range(range, cx));
        }
    }

    pub(crate) fn ed_set_selected_range_with_direction(
        &mut self,
        range: std::ops::Range<usize>,
        reversed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.uses_live_editor() {
            self.live_editor.update(cx, |state, cx| {
                state.set_selected_range_with_direction(range, reversed, cx);
            });
        } else {
            self.editor.update(cx, |state, cx| {
                state.set_selected_range_with_direction(range, reversed, cx);
            });
        }
    }

    pub(crate) fn ed_set_selections(
        &mut self,
        ranges: &[std::ops::Range<usize>],
        cx: &mut Context<Self>,
    ) {
        let Some((first, rest)) = ranges.split_first() else {
            return;
        };
        if self.uses_live_editor() {
            let primary = first.clone();
            let extras = rest.to_vec();
            self.live_editor.update(cx, |state, cx| {
                state.set_selections(primary, extras, cx);
            });
        } else {
            self.editor.update(cx, |state, cx| {
                state.set_selected_range(first.clone(), cx);
                for range in rest {
                    state.add_selection(range.clone(), cx);
                }
            });
        }
    }

    pub(crate) fn ed_replace_range(
        &mut self,
        range: std::ops::Range<usize>,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.uses_live_editor() {
            self.live_editor.update(cx, |state, cx| {
                state.replace_range(range, replacement, cx);
            });
            let new_text = self.live_editor.read(cx).value().to_owned();
            if new_text != self.content {
                self.content = new_text;
                self.textarea_stale = true;
                self.document_changed(cx);
            }
        } else {
            let value = replacement.to_owned();
            self.editor.update(cx, |state, cx| {
                state.set_selected_range(range, cx);
                state.replace(value, window, cx);
            });
            let new_text = self.editor.read(cx).value().to_string();
            if new_text != self.content {
                self.content = new_text;
                self.document_changed(cx);
            }
            self.sync_to_live_editor(None, cx);
        }
    }

    pub(crate) fn ed_insert_at(
        &mut self,
        offset: usize,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ed_replace_range(offset..offset, text, window, cx);
    }

    pub(crate) fn ed_set_value_and_cursor(
        &mut self,
        text: String,
        cursor: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = cursor.min(text.len());
        self.content = text;
        if self.uses_live_editor() {
            self.sync_to_live_editor(Some(cursor..cursor), cx);
            self.textarea_stale = true;
        } else {
            let text_for_ta = self.content.clone();
            self.editor.update(cx, |state, cx| {
                state.set_value(text_for_ta, window, cx);
                state.set_selected_range(cursor..cursor, cx);
            });
            self.sync_to_live_editor(Some(cursor..cursor), cx);
        }
    }

    pub(crate) fn ed_visible_row_range(&self, cx: &App) -> Option<std::ops::Range<usize>> {
        if self.uses_live_editor() {
            self.live_editor.read(cx).visible_line_range()
        } else {
            self.editor.read(cx).visible_row_range()
        }
    }

    fn active_editor_focus_handle(&self, cx: &App) -> FocusHandle {
        if self.uses_live_editor() {
            self.live_editor.read(cx).focus_handle(cx)
        } else {
            self.editor.read(cx).presentation().focus_handle().clone()
        }
    }

    pub(crate) fn sync_to_live_editor(
        &self,
        selection: Option<std::ops::Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        let needs_text = self.live_editor.read(cx).value() != self.content;
        if !needs_text && selection.is_none() {
            return;
        }
        let content = self.content.clone();
        self.live_editor.update(cx, |state, cx| {
            if needs_text {
                state.set_value(content, cx);
            }
            if let Some(range) = selection {
                state.set_selected_range(range, cx);
            }
        });
    }

    pub fn set_live_preview(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let was_live = self.uses_live_editor();
        self.config.editor.live_preview = enabled;
        self.user.editor.live_preview = enabled;
        let now_live = self.uses_live_editor();
        if was_live != now_live {
            if now_live {
                let sel = self.editor.read(cx).selected_range();
                self.sync_to_live_editor(Some(sel), cx);
                self.sync_live_search_highlights(cx);
            } else {
                self.textarea_stale = true;
            }
            self.focus_pending = true;
        }
        self.save_config();
        cx.notify();
    }

    pub fn toggle_live_preview(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.editor.live_preview;
        self.set_live_preview(next, cx);
        let lang = self.lang();
        self.toast(if next {
            lang.t("Live Preview", "Live Preview")
        } else {
            lang.t("Исходный код", "Source Mode")
        });
    }

    pub fn set_live_reveal(&mut self, reveal: crate::config::LiveReveal, cx: &mut Context<Self>) {
        self.config.editor.live_reveal = reveal;
        self.user.editor.live_reveal = reveal;
        self.live_editor.update(cx, |state, cx| {
            state.set_reveal_policy(reveal.to_policy(), cx);
        });
        self.save_config();
        cx.notify();
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    /// Monotonic `(instance_id, generation)` pair bumped on every buffer change.
    pub fn content_stamp(&self) -> (u64, u64) {
        (self.instance_id, self.content_generation)
    }

    /// Word, character and line counts of the open note.
    ///
    /// Distinct from a fresh scan per call: the status bar asks for all three
    /// on every frame, so the result is reused until the buffer changes.
    pub fn document_stats(&mut self) -> DocumentStats {
        if let Some((cached_gen, stats)) = self.stats_cache {
            if cached_gen == self.content_generation {
                return stats;
            }
        }
        let stats = DocumentStats {
            words: self.content.split_whitespace().count(),
            chars: self.content.chars().count(),
            lines: if self.content.is_empty() {
                0
            } else {
                self.content.split('\n').count()
            },
        };
        self.stats_cache = Some((self.content_generation, stats));
        stats
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            let prev = self.mode;
            let was_live = self.uses_live_editor();
            if prev != ViewMode::Preview && mode == ViewMode::Preview {
                self.pending_preview_scroll_ratio = self.editor_scroll_ratio(cx).map(|r| (r, 8));
                self.pending_editor_scroll_ratio = None;
            } else if prev == ViewMode::Preview && mode != ViewMode::Preview {
                self.pending_editor_scroll_ratio = self.preview_scroll_ratio().map(|r| (r, 8));
                self.pending_preview_scroll_ratio = None;
            }
            self.mode = mode;
            let now_live = self.uses_live_editor();
            if !was_live && now_live {
                let sel = self.editor.read(cx).selected_range();
                self.sync_to_live_editor(Some(sel), cx);
                self.sync_live_search_highlights(cx);
            } else if was_live && !now_live {
                self.textarea_stale = true;
            }
            self.focus_pending = true;
        }
        self.persist_draft();
        cx.notify();
    }

    pub fn preview_scroll(&self) -> &ScrollHandle {
        &self.preview_scroll
    }

    pub fn editor_scrollbar_context(
        &self,
    ) -> Option<gpui_kit::base::input::EditorScrollbarContext> {
        self.editor_scrollbar.borrow().clone()
    }

    fn editor_scroll_ratio(&self, cx: &App) -> Option<f32> {
        if self.uses_live_editor() {
            let len = self.content.len();
            if len > 0 {
                let cursor = self.live_editor.read(cx).cursor();
                if cursor > 0 {
                    return Some((cursor as f32 / len as f32).clamp(0.0, 1.0));
                }
            }
            let top = self
                .live_editor
                .read(cx)
                .list_state()
                .logical_scroll_top()
                .item_ix;
            let lines = self.live_editor.read(cx).buffer().line_count();
            if lines > 1 && top > 0 {
                return Some((top as f32 / (lines - 1) as f32).clamp(0.0, 1.0));
            }
            return None;
        }
        use gpui_kit::base::ScrollbarHandle as _;
        if let Some(ctx) = self.editor_scrollbar_context() {
            let max_y = (ctx.content_size().height - ctx.viewport_bounds().size.height).as_f32();
            if max_y > 1.0 {
                return Some((ctx.offset().y.as_f32().abs() / max_y).clamp(0.0, 1.0));
            }
        }
        let len = self.content.len();
        if len > 0 {
            let cursor = self.editor.read(cx).selected_range().start;
            if cursor > 0 {
                return Some((cursor as f32 / len as f32).clamp(0.0, 1.0));
            }
        }
        None
    }

    fn preview_scroll_ratio(&self) -> Option<f32> {
        let max_y = self.preview_scroll.max_offset().y.as_f32().abs();
        if max_y > 1.0 {
            Some((self.preview_scroll.offset().y.as_f32().abs() / max_y).clamp(0.0, 1.0))
        } else {
            None
        }
    }

    pub fn sidebar_open(&self) -> bool {
        self.sidebar_open
    }

    pub fn has_path(&self) -> bool {
        self.vault_ops.path().is_some()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty()
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn markdown_enhancers(&self) -> &[std::sync::Arc<dyn module::MarkdownEnhancer>] {
        &self.markdown_enhancers
    }

    /// Save the user's own config, without leaking theme-provided surface
    /// styles or preset typography into it.
    pub(crate) fn save_config(&self) {
        let mut config = self.config.clone();
        config.styles = self.reload.base_styles().clone();
        // `self.user` is the user's file: write those values, never the
        // preset-derived ones. Re-reading the disk here would resurrect the
        // old values over an edit made through Settings.
        config.ui = self.user.ui.clone();
        config.preview = self.user.preview.clone();
        config.layout = self.user.layout.clone();
        config.pinned = self.user.pinned.clone();
        let _ = config.save();
    }

    pub fn modules(&self) -> Registry {
        self.modules.clone()
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// The question the in-app modal is showing, if any.
    ///
    /// Public so the headless tests can assert what is on screen; the modal
    /// itself is answered through its buttons or `Y`/`N`/`S`/`Esc`.
    pub fn dialog(&self) -> Option<&Dialog> {
        self.dialog.as_ref()
    }

    /// The single icon decision: the SVG for `icon` (honouring user overrides
    /// from `~/.config/mdpad/icons/<name>.svg`), or its text glyph when
    /// `ui.glyph_icons` is on.
    ///
    /// Both branches fill the same `size`×`size` slot, so the flag cannot
    /// change a toolbar or status row's geometry — only what is drawn in it.
    pub fn icon(&self, icon: crate::icons::Icon, size: f32, color: Hsla) -> AnyElement {
        if self.config.ui.glyph_icons {
            return crate::icons::glyph(icon, size, color);
        }
        let svg = match self.reload.icon(icon.name()) {
            Some(data) => crate::icons::icon_with(data, size, color),
            None => crate::icons::icon(icon, size, color),
        };
        // Debug-only bookkeeping (no layout, no paint): lets the headless
        // tests assert that this slot holds an image and not a glyph.
        svg.debug_selector(|| format!("icon-{}", icon.name()))
            .into_any_element()
    }

    pub fn option_bool(&self, module: &str, key: &str, default: bool) -> bool {
        self.config.option_bool(module, key, default)
    }

    pub fn option_f32(&self, module: &str, key: &str, default: f32) -> f32 {
        self.config.option_f32(module, key, default)
    }

    pub fn option_text(&self, module: &str, key: &str, default: &str) -> String {
        self.config.option_text(module, key, default)
    }

    pub fn options_snapshot(
        &self,
    ) -> std::collections::BTreeMap<String, std::collections::BTreeMap<String, toml::Value>> {
        self.config.options.clone()
    }

    pub fn set_module_enabled(&mut self, module: &str, enabled: bool, cx: &mut Context<Self>) {
        let list = &mut self.config.modules.enabled;
        if enabled {
            if !list.iter().any(|id| id == module) {
                list.push(module.to_owned());
            }
        } else {
            list.retain(|id| id != module);
        }
        self.save_config();
        self.sync_modules(&self.config.clone());
        self.sync_live_widget_provider(cx);
        cx.notify();
    }

    pub fn dispatch_module_command(&mut self, module: &str, action: &str, cx: &mut Context<Self>) {
        self.dispatch_module_action(module, action, None, cx);
    }

    pub fn dispatch_module_text(
        &mut self,
        module: &str,
        action: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(module) = module::module_by_id(&self.modules, module) {
            module.command_text(action, text);
            cx.notify();
        }
    }

    pub fn dispatch_module_action(
        &mut self,
        module: &str,
        action: &str,
        value: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        if let Some(module) = module::module_by_id(&self.modules, module) {
            module.command_action(action, value);
            cx.notify();
        }
    }

    /// Write the current document without dialogs or toasts.
    ///
    /// Fails with `WouldBlock` when the file changed on disk since we last read
    /// or wrote it; the caller decides whether to overwrite, reload or save as.
    fn save_silently(&mut self) -> std::io::Result<()> {
        self.autosave_since = None;
        let Some(path) = self.vault_ops.path_buf() else {
            return Ok(());
        };
        if !self.dirty {
            return Ok(());
        }
        if crate::fsx::changed_since(&path, self.file_stamp) {
            self.conflict = true;
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                self.lang()
                    .t("файл изменён на диске", "file changed on disk"),
            ));
        }
        crate::fsx::write_atomic(&path, &self.content)?;
        self.saved = self.content.clone();
        self.dirty = false;
        self.conflict_resolved();
        self.file_stamp = crate::fsx::stamp(&path);
        self.persist_draft();
        Ok(())
    }

    /// The conflict, if there was one, no longer applies: the buffer and the
    /// file agree, so the next disk change may ask again.
    fn conflict_resolved(&mut self) {
        self.conflict = false;
        self.conflict_asked = false;
    }

    /// Save before an operation that needs the buffer on disk.
    ///
    /// A failure cancels the operation: better to leave the vault untouched
    /// than to act on a document whose edits are still only in memory.
    ///
    /// The draft is flushed either way, synchronously: an operation that
    /// follows may replace the buffer (open, switch, save as), and the draft
    /// is the only other copy of the text that is being left behind.
    fn flush_document(&mut self) -> bool {
        let lang = self.lang();
        if self.vault_ops.path_buf().is_none() && self.dirty {
            self.flush_draft();
            self.toast(lang.t(
                "Сохраните безымянную заметку (Ctrl+S) перед открытием другой",
                "Save the untitled note (Ctrl+S) before opening another",
            ));
            return false;
        }
        let outcome = self.save_silently();
        self.flush_draft();
        match outcome {
            Ok(()) => true,
            Err(_) => {
                self.toast(lang.t(
                    "Заметка не сохранена — операция отменена",
                    "Note not saved — action cancelled",
                ));
                false
            }
        }
    }

    fn tick_autosave(&mut self, cx: &mut Context<Self>) {
        // Backstop for the draft gate: the trailing timer normally flushes a
        // deferred change long before this one-second tick, but a lost timer
        // task must not leave the buffer only in memory.
        self.flush_draft_if_due(cx);
        // A question is on screen: writing behind it would answer for the user.
        if self.dialog.is_some() {
            return;
        }
        if !self.config.editor.autosave || !self.dirty || !self.vault_ops.path().is_some() {
            if !self.dirty {
                self.autosave_since = None;
            }
            return;
        }
        let Some(since) = self.autosave_since else {
            self.autosave_since = Some(Instant::now());
            return;
        };
        let delay = Duration::from_millis(self.config.editor.autosave_ms.max(200));
        if since.elapsed() < delay {
            return;
        }
        self.autosave_now(cx);
    }

    /// Autosave once, ignoring the write interval the tick waits out.
    ///
    /// The timer uses this too; it is public so the headless tests can drive
    /// the conflict path without sleeping past `autosave_ms`.
    pub fn autosave_now(&mut self, cx: &mut Context<Self>) {
        let was_dirty = self.dirty;
        let outcome = self.save_silently();
        if let Err(ref err) = outcome {
            if err.kind() != std::io::ErrorKind::WouldBlock {
                let lang = self.lang();
                self.toast(match lang {
                    crate::i18n::Lang::Ru => format!("Не удалось автосохранить: {err}"),
                    crate::i18n::Lang::En => format!("Autosave failed: {err}"),
                });
                cx.notify();
                return;
            }
        }
        // A conflict stops the loop; render() asks what to do with the file.
        if self.conflict || (was_dirty && !self.dirty) {
            cx.notify();
        }
    }

    fn check_config(&mut self, cx: &mut Context<Self>) {
        if self.reload.stale() {
            self.reload_config(cx);
        }
    }

    pub(crate) fn reload_config(&mut self, cx: &mut Context<Self>) {
        self.transition += 1;
        let (mut config, config_warning) = Config::load_user_checked();
        self.user = config.clone();
        config.apply_theme();
        self.sync_modules(&config);
        self.config = config;
        self.reload.reload(&mut self.config);
        if let Some(warning) = config_warning {
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
        self.parsed_keymap = ParsedKeyMap::from_config(&self.config, cx.platform_info().os);
        self.measured_workspace = None;
        self.reapply_theme(cx);
        self.persist_draft();
        cx.notify();
    }

    /// Push `config.ui` plus the theme's overrides into the GPUI theme.
    ///
    /// Every path that re-reads the files or switches kind goes through here,
    /// so a new one cannot forget the overrides and lose the user's colours.
    fn reapply_theme(&self, cx: &mut Context<Self>) {
        theme::apply(cx, self.kind, &self.config.ui, self.reload.overrides());
        self.sync_live_theme(cx);
        self.sync_live_widget_provider(cx);
    }

    pub(crate) fn sync_live_widget_provider(&self, cx: &mut Context<Self>) {
        let vault_root = self.vault_ops.vault().map(|v| v.root.clone());
        let provider = std::sync::Arc::new(crate::live_widgets::MdPadLiveWidgetProvider {
            image_base: crate::images::resolve_base(
                &self.config.images,
                self.vault_ops.path(),
                vault_root.as_deref(),
            ),
            vault_root,
            config: self.config.clone(),
            enhancers: self.markdown_enhancers.clone(),
        });
        self.live_editor.update(cx, |state, cx| {
            state.set_widget_provider(Some(provider), cx);
        });
    }

    fn handle_live_link_click(&mut self, url: &str, is_wikilink: bool, cx: &mut Context<Self>) {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return;
        }
        if is_wikilink {
            let found = self
                .vault_ops
                .vault()
                .and_then(|v| v.find_note_by_wikilink(trimmed));
            if let Some(path) = found {
                self.pending_open_note = Some(path);
                cx.notify();
            } else {
                let lang = self.lang();
                self.toast(match lang {
                    crate::i18n::Lang::Ru => format!("Заметка не найдена: {trimmed}"),
                    crate::i18n::Lang::En => format!("Note not found: {trimmed}"),
                });
            }
            return;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("mailto:")
        {
            cx.open_url(trimmed);
            return;
        }
        let target = trimmed.split('#').next().unwrap_or(trimmed).trim();
        if target.is_empty() {
            return;
        }
        let resolved = self
            .vault_ops
            .path()
            .and_then(Path::parent)
            .map(|dir| dir.join(target))
            .filter(|p| p.is_file())
            .or_else(|| {
                self.vault_ops
                    .vault()
                    .map(|v| v.root.join(target))
                    .filter(|p| p.is_file())
            })
            .or_else(|| {
                self.vault_ops
                    .vault()
                    .and_then(|v| v.find_note_by_wikilink(target))
            });
        if let Some(path) = resolved {
            self.pending_open_note = Some(path);
            cx.notify();
        }
    }

    fn sync_live_theme(&self, cx: &mut Context<Self>) {
        let colors = Theme::global(cx).colors;
        let tokens = crate::theme::Tokens::get(cx);
        let ui = &self.config.ui;
        let preview = &self.config.preview;
        let background =
            crate::theme::color(&self.config.styles.editor.background, colors.background);
        let live_theme = tuff_live::LiveTheme {
            background,
            foreground: colors.foreground,
            muted_marker: tokens.secondary_fg,
            accent: colors.primary,
            selection: tokens.select_bg.opacity(0.28),
            caret: colors.caret,
            code_bg: tokens.code_bg,
            code_fg: colors.foreground,
            link: tokens.link,
            quote_bar: tokens.quote_bar,
            hr: tokens.hr,
            highlight_bg: colors.primary.opacity(0.22),
            search_match: tokens.warn.opacity(0.24),
            search_current: colors.primary.opacity(0.42),
            font_family: preview
                .font_family
                .clone()
                .unwrap_or_else(|| ui.mono_font_family.clone()),
            mono_font_family: ui.mono_font_family.clone(),
            font_size: preview.font_size.unwrap_or(ui.mono_font_size),
            line_height_factor: preview.line_height.unwrap_or(1.71),
            heading_scale: preview.heading_scale.unwrap_or(1.65),
            heading_marks: preview.heading_marks.unwrap_or(false),
            heading_rules: preview.heading_rules.unwrap_or(true),
            mono_task_markers: preview.mono_task_markers.unwrap_or(false),
            callout_labels: match self.lang() {
                crate::i18n::Lang::Ru => tuff_live::CalloutKind::default_title_ru,
                crate::i18n::Lang::En => tuff_live::CalloutKind::default_title,
            },
            padding_x: 0.0,
            padding_y: 0.0,
            block_cursor: self.config.editor.vim && self.vim.mode() != VimMode::Insert,
        };
        let policy = self.config.editor.live_reveal.to_policy();
        self.live_editor.update(cx, |state, cx| {
            state.set_theme(live_theme, cx);
            state.set_reveal_policy(policy, cx);
        });
    }

    fn sync_modules(&mut self, config: &Config) {
        let signature = module::composition_signature(config);
        if signature == self.module_signature {
            return;
        }
        self.modules = (self.module_builder)(config);
        self.module_signature = signature;
        self.markdown_enhancers = module::markdown_enhancers(&self.modules);
        self.warnings = module::validate(config, &self.modules);
    }

    /// Re-read `layout.json` without touching modules or the document.
    pub fn reload_layout(&mut self, cx: &mut Context<Self>) {
        self.transition += 1;
        let mut config = Config::load_user();
        self.user = config.clone();
        config.apply_theme();
        self.config = config;
        self.reload.reload(&mut self.config);
        self.measured_workspace = None;
        self.reapply_theme(cx);
        cx.notify();
    }

    pub fn module_options_json(&self, module: &str) -> String {
        let map = self.config.options.get(module).cloned().unwrap_or_default();
        serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_owned())
    }

    pub fn set_option(
        &mut self,
        module: &str,
        key: &str,
        value: toml::Value,
        cx: &mut Context<Self>,
    ) {
        self.config
            .options
            .entry(module.to_owned())
            .or_default()
            .insert(key.to_owned(), value);
        self.save_config();
        cx.notify();
    }

    pub fn ui_config(&self) -> crate::config::UiConfig {
        self.config.ui.clone()
    }

    pub fn lang(&self) -> crate::i18n::Lang {
        self.config.ui.lang()
    }

    pub fn layout_config(&self) -> crate::config::LayoutConfig {
        self.config.layout.clone()
    }

    pub fn apply_settings(
        &mut self,
        ui: crate::config::UiConfig,
        layout: crate::config::LayoutConfig,
        cx: &mut Context<Self>,
    ) {
        // Pin only the fields the user actually changed, and store them in
        // the user's own config. The rest keeps following the active preset,
        // so switching presets stays reversible.
        self.user
            .pinned
            .ui
            .pin_diff(&mut self.user.ui, &self.config.ui, &ui);
        self.user
            .pinned
            .layout
            .pin_diff(&mut self.user.layout, &self.config.layout, &layout);
        // The Document tab edits mono_font_size / mono_font_family. Read mode
        // must follow those, while a preset that sets [preview] must not win
        // over an explicit user change. Mirror on every change - guarding this
        // with `pinned.is_none()` froze read mode at the first chosen size.
        let previous = self.config.ui.clone();
        if previous.mono_font_size != ui.mono_font_size {
            self.user.preview.font_size = Some(ui.mono_font_size);
            self.user.pinned.preview.font_size = Some(ui.mono_font_size);
            self.config.preview.font_size = Some(ui.mono_font_size);
        }
        if previous.mono_font_family != ui.mono_font_family {
            self.user.preview.font_family = Some(ui.mono_font_family.clone());
            self.user.pinned.preview.font_family = Some(ui.mono_font_family.clone());
            self.config.preview.font_family = Some(ui.mono_font_family.clone());
        }
        if self.config.ui.language != ui.language {
            self.user.ui.language = ui.language.clone();
        }
        self.config.ui = ui;
        self.config.layout = layout;
        self.reapply_theme(cx);
        self.save_config();
        cx.notify();
    }

    /// Apply a user edit to `[preview]` (the reading-mode typography).
    ///
    /// Same rule as [`Self::apply_settings`]: changed fields are pinned, so
    /// the active preset cannot override them on the next reload.
    pub fn apply_preview(&mut self, preview: crate::config::PreviewConfig, cx: &mut Context<Self>) {
        self.user
            .pinned
            .preview
            .pin_diff(&mut self.user.preview, &self.config.preview, &preview);
        self.config.preview = preview;
        self.save_config();
        cx.notify();
    }

    pub fn current_path(&self) -> Option<&Path> {
        self.vault_ops.path()
    }

    pub fn vault(&self) -> Option<&Vault> {
        self.vault_ops.vault()
    }

    pub fn expanded(&self) -> &HashSet<PathBuf> {
        self.vault_ops.expanded()
    }

    pub fn clear_sidebar_focus(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_focus {
            self.sidebar_focus = false;
            self.sidebar_pending_g = false;
            cx.notify();
        }
    }

    pub fn sidebar_focused(&self) -> bool {
        self.sidebar_focus
    }

    pub fn sidebar_scroll(&self) -> &UniformListScrollHandle {
        &self.sidebar_scroll
    }

    pub fn sidebar_cursor(&self) -> Option<usize> {
        if self.sidebar_focus {
            Some(self.sidebar_index)
        } else {
            None
        }
    }

    /// Visible sidebar rows in render order: folders first, children of
    /// expanded folders right after them.
    pub fn sidebar_rows(&self) -> Vec<SidebarRow> {
        fn walk(
            nodes: &[crate::vault::Node],
            depth: usize,
            expanded: &HashSet<PathBuf>,
            out: &mut Vec<SidebarRow>,
        ) {
            for node in nodes {
                let open = node.is_dir && expanded.contains(&node.path);
                out.push(SidebarRow {
                    path: node.path.clone(),
                    name: node.name.clone(),
                    is_dir: node.is_dir,
                    open,
                    depth,
                });
                if open {
                    walk(&node.children, depth + 1, expanded, out);
                }
            }
        }
        let mut rows = Vec::new();
        if let Some(vault) = self.vault_ops.vault() {
            walk(&vault.children, 0, self.vault_ops.expanded(), &mut rows);
        }
        rows
    }

    pub fn focus_sidebar(&mut self, cx: &mut Context<Self>) {
        if !self.sidebar_open {
            self.toggle_sidebar(cx);
        }
        let rows = self.sidebar_rows();
        if rows.is_empty() {
            self.sidebar_index = 0;
        } else {
            let current = self.current_path().map(Path::to_path_buf);
            self.sidebar_index = current
                .and_then(|path| rows.iter().position(|row| row.path == path))
                .unwrap_or_else(|| self.sidebar_index.min(rows.len() - 1));
        }
        self.sidebar_focus = true;
        self.sidebar_pending_g = false;
        self.sidebar_scroll
            .scroll_to_item(self.sidebar_index, ScrollStrategy::Nearest);
        cx.notify();
    }

    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_focus = false;
        self.sidebar_pending_g = false;
        if self.mode == ViewMode::Preview {
            // The editor is hidden in read mode. Keeping focus on its
            // textarea would swallow Space/e, arrows and clipboard keys that
            // belong to the preview.
            self.focus.focus(window, cx);
        } else if self.uses_live_editor() {
            self.live_editor
                .update(cx, |state, cx| state.focus(window, cx));
        } else {
            self.editor.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    fn handle_sidebar_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mapped = self.vim_normalize(event);
        let key = mapped.as_str();
        let rows = self.sidebar_rows();
        if rows.is_empty() {
            if key == "escape" {
                self.focus_editor(window, cx);
            }
            return true;
        }
        let last = rows.len() - 1;
        self.sidebar_index = self.sidebar_index.min(last);
        if key != "g" {
            self.sidebar_pending_g = false;
        }
        match key {
            "escape" => {
                self.focus_editor(window, cx);
                return true;
            }
            "j" | "down" => {
                self.sidebar_index = (self.sidebar_index + 1).min(last);
            }
            "k" | "up" => {
                self.sidebar_index = self.sidebar_index.saturating_sub(1);
            }
            "G" => self.sidebar_index = last,
            "g" => {
                if self.sidebar_pending_g {
                    self.sidebar_pending_g = false;
                    self.sidebar_index = 0;
                } else {
                    self.sidebar_pending_g = true;
                }
            }
            "l" | "right" | "enter" => {
                let row = rows[self.sidebar_index].clone();
                if row.is_dir {
                    if self.vault_ops.expanded().contains(&row.path) {
                        if self.sidebar_index < last {
                            self.sidebar_index += 1;
                        }
                    } else {
                        self.vault_ops.expanded_mut().insert(row.path);
                    }
                } else {
                    self.open_note(row.path, window, cx);
                    self.focus_editor(window, cx);
                    return true;
                }
            }
            "h" | "left" => {
                let row = rows[self.sidebar_index].clone();
                if row.is_dir && self.vault_ops.expanded().contains(&row.path) {
                    self.vault_ops.expanded_mut().remove(&row.path);
                } else if let Some(parent) = row.path.parent() {
                    if let Some(index) = rows
                        .iter()
                        .rposition(|row| row.is_dir && row.path == parent)
                    {
                        self.sidebar_index = index;
                    }
                }
            }
            "a" | "A" => {
                let row = rows[self.sidebar_index].clone();
                let dir = if row.is_dir {
                    Some(row.path.clone())
                } else {
                    row.path.parent().map(Path::to_path_buf)
                };
                if let Some(dir) = dir {
                    if key == "a" {
                        self.new_note(dir, window, cx);
                    } else {
                        self.new_folder(dir, window, cx);
                    }
                }
                return true;
            }
            "r" => {
                let row = rows[self.sidebar_index].clone();
                self.begin_rename(row.path, row.is_dir, window, cx);
                return true;
            }
            "d" => {
                let row = rows[self.sidebar_index].clone();
                self.delete_node(row.path, row.is_dir, window, cx);
                return true;
            }
            "c" => {
                let row = rows[self.sidebar_index].clone();
                self.duplicate_node(row.path, window, cx);
                return true;
            }
            "y" => {
                let row = rows[self.sidebar_index].clone();
                self.yank_node(row.path, false, cx);
                return true;
            }
            "x" => {
                let row = rows[self.sidebar_index].clone();
                self.yank_node(row.path, true, cx);
                return true;
            }
            "p" => {
                let row = rows[self.sidebar_index].clone();
                let dir = if row.is_dir {
                    Some(row.path.clone())
                } else {
                    row.path.parent().map(Path::to_path_buf)
                };
                if let Some(dir) = dir {
                    self.paste_node(dir, window, cx);
                }
                return true;
            }
            "Y" => {
                let row = rows[self.sidebar_index].clone();
                self.copy_node_path(row.path, cx);
                return true;
            }
            "R" => {
                self.refresh_vault();
                cx.notify();
                return true;
            }
            "q" => {
                self.focus_editor(window, cx);
                return true;
            }
            _ => {}
        }
        self.sidebar_scroll
            .scroll_to_item(self.sidebar_index, ScrollStrategy::Nearest);
        cx.notify();
        true
    }

    /// Keys that work regardless of the focused pane: Ctrl+H moves to the
    /// sidebar, Ctrl+L returns to the editor. While the sidebar is focused
    /// it consumes navigation keys so the document cannot be edited.
    pub fn handle_pane_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let control = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        let plain = !control && !event.keystroke.modifiers.alt;
        if self.mode == ViewMode::Preview && plain {
            if key == "space" {
                self.pending_space = true;
                return true;
            }
            if self.pending_space && key == "e" {
                self.pending_space = false;
                self.toggle_sidebar(cx);
                return true;
            }
            self.pending_space = false;
        }
        if self.rename.is_some() {
            return false;
        }
        if control && key == "h" && !self.sidebar_focus {
            self.focus_sidebar(cx);
            return true;
        }
        if control && key == "l" && self.sidebar_focus {
            self.focus_editor(window, cx);
            return true;
        }
        if !self.sidebar_focus {
            return false;
        }
        if event.keystroke.modifiers.control
            || event.keystroke.modifiers.alt
            || event.keystroke.modifiers.platform
        {
            return false;
        }
        self.handle_sidebar_key(event, window, cx)
    }

    pub fn toggle_expanded(&mut self, path: PathBuf) {
        self.vault_ops.toggle_expanded(path);
    }

    pub(crate) fn toast(&mut self, message: impl Into<String>) {
        self.toast = Some((
            message.into(),
            Instant::now() + Duration::from_secs(TOAST_SECONDS),
        ));
    }

    fn sync_from_editor(&mut self, editor: Entity<TextareaState>, cx: &mut Context<Self>) {
        if self.syncing_textarea {
            return;
        }
        let text = editor.read(cx).value().to_string();
        if text != self.content {
            if !self.config.editor.vim && !self.suppress_typing_undo {
                let now = Instant::now();
                let diff = text.len().abs_diff(self.content.len());
                let boundary = diff > 1
                    || text.ends_with([' ', '\n'])
                    || self
                        .last_edit_undo_at
                        .is_none_or(|at| now.duration_since(at) > Duration::from_millis(500));
                if boundary {
                    self.vim_push_undo(cx);
                    self.last_edit_undo_at = Some(now);
                }
            }
            self.content = text;
            self.sync_to_live_editor(None, cx);
            self.document_changed(cx);
            if self.find.is_some() {
                self.refresh_find_matches(cx);
                self.sync_live_search_highlights(cx);
            }
        }
        cx.notify();
    }

    fn sync_from_live_editor(
        &mut self,
        live: Entity<tuff_live::LiveEditorState>,
        cx: &mut Context<Self>,
    ) {
        let text = live.read(cx).value().to_owned();
        if text != self.content {
            if !self.config.editor.vim && !self.suppress_typing_undo {
                let now = Instant::now();
                let diff = text.len().abs_diff(self.content.len());
                let boundary = diff > 1
                    || text.ends_with([' ', '\n'])
                    || self
                        .last_edit_undo_at
                        .is_none_or(|at| now.duration_since(at) > Duration::from_millis(500));
                if boundary {
                    self.vim_push_undo(cx);
                    self.last_edit_undo_at = Some(now);
                }
            }
            self.content = text;
            self.textarea_stale = true;
            self.document_changed(cx);
            if self.find.is_some() {
                self.refresh_find_matches(cx);
                self.sync_live_search_highlights(cx);
            }
        }
        cx.notify();
    }

    pub fn undo_non_vim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.suppress_typing_undo = true;
        self.vim_undo_last(window, cx);
        self.suppress_typing_undo = false;
        self.last_edit_undo_at = None;
    }

    pub fn redo_non_vim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.suppress_typing_undo = true;
        self.vim_redo_last(window, cx);
        self.suppress_typing_undo = false;
        self.last_edit_undo_at = None;
    }

    /// Write the current document state into `draft`, reusing its buffers.
    ///
    /// One place fills a [`Draft`]: the writer calls this on every change with
    /// the draft it already owns, so a keystroke copies the text instead of
    /// allocating and freeing a fresh pair of 200 KiB strings.
    fn refresh_draft(&self, draft: &mut Draft) {
        draft.version = crate::store::DRAFT_VERSION;
        draft.content.clone_from(&self.content);
        draft.saved.clone_from(&self.saved);
        draft.name.clone_from(&self.name);
        draft.path = self
            .vault_ops
            .path()
            .map(|path| path.to_string_lossy().into_owned());
        draft.mode = self.mode;
        draft.theme = self.kind;
        draft.vault = self
            .vault_ops
            .vault()
            .map(|vault| vault.root.to_string_lossy().into_owned());
        draft.sidebar_open = self.sidebar_open;
    }

    /// Write the draft now, off the UI thread.
    ///
    /// Mode, theme, layout, path and save callbacks go through here: they are
    /// rare and user-visible, so they never wait for the typing gate. The
    /// serialise and the atomic write happen on the background executor; a
    /// handful of these call sites then [`Self::flush_draft`] to make the
    /// change durable before the document moves on.
    fn persist_draft(&mut self) {
        self.queue_draft();
        self.start_draft_write(Instant::now());
    }

    /// Hand the newest buffer to the writer: one copy, no clock, no disk.
    ///
    /// Every change does this, so the writer's next write can only ever be the
    /// newest text — a write that is already in flight cannot put older text
    /// on disk after a newer change.
    fn queue_draft(&mut self) {
        self.draft_writer.update(|draft| self.refresh_draft(draft));
    }

    /// Ask for a write now and spawn the pump if it is idle.
    ///
    /// The gate's timestamps move at hand-off, not at completion, so the
    /// spacing policy is unchanged by the write moving off the UI thread.
    fn start_draft_write(&mut self, now: Instant) {
        self.draft_pending = None;
        self.draft_written = Some(now);
        if self.draft_writer.kick() {
            let writer = self.draft_writer.clone();
            // Blocking file IO on a background thread: it must never touch the
            // UI thread, and it does not — `pump` knows nothing about GPUI.
            self.executor.spawn(async move { writer.pump() }).detach();
        }
    }

    /// Write what is still queued and wait for the write in flight.
    ///
    /// Used where a lost draft would matter: quitting, switching or saving the
    /// document as something else, and before an operation that replaces the
    /// buffer. On return the newest queued text is on disk: `flush` takes the
    /// same write lock the background pump holds, so it waits for that write
    /// and then writes whatever is newer.
    fn flush_draft(&mut self) {
        self.draft_writer.flush();
        self.draft_pending = None;
        self.draft_written = Some(Instant::now());
    }

    /// Write the pending draft if the gate allows it, else arm the flush.
    ///
    /// The whole policy lives in [`crate::store::draft_write_due`]: one write
    /// per `DRAFT_WRITE_INTERVAL` while the buffer keeps changing, and no
    /// change waits longer than `DRAFT_WRITE_MAX_DELAY`.
    fn flush_draft_if_due(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let Some(pending) = self.draft_pending else {
            return;
        };
        if crate::store::draft_write_due(now, pending, self.draft_written) {
            self.start_draft_write(now);
        } else {
            self.schedule_draft_flush(cx);
        }
    }

    /// One timer per pending change, not one per keystroke.
    ///
    /// It re-runs the gate when it fires, so a change that is still too fresh
    /// simply arms a later timer. Nothing is written if a `persist_draft` (or
    /// a note save) filled the gap in the meantime.
    fn schedule_draft_flush(&mut self, cx: &mut Context<Self>) {
        if self.draft_flush_scheduled {
            return;
        }
        self.draft_flush_scheduled = true;
        let this = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(crate::store::DRAFT_WRITE_INTERVAL)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.draft_flush_scheduled = false;
                this.flush_draft_if_due(cx);
            });
        })
        .detach();
    }

    /// Recompute the dirty flag after the buffer changed and schedule autosave.
    ///
    /// Typing, the toolbar and checkbox clicks all went through their own copy
    /// of this; one place keeps the autosave timer honest.
    pub(crate) fn document_changed(&mut self, cx: &mut Context<Self>) {
        self.content_generation += 1;
        self.dirty = self.content != self.saved;
        if self.dirty {
            self.autosave_since.get_or_insert_with(Instant::now);
        } else {
            self.autosave_since = None;
        }
        self.draft_pending.get_or_insert_with(Instant::now);
        // Hand the newest text over on every change: the write itself waits
        // for the gate, but a write already in flight must never put older
        // text on disk after this one.
        self.queue_draft();
        self.flush_draft_if_due(cx);
        if self.vim_search_hl
            || (self.vim.mode() == VimMode::Command && self.vim.command().is_search())
        {
            self.refresh_vim_search_highlight(cx);
        }
    }

    /// Re-read the stamp of the open note after it was written or moved.
    fn refresh_stamp(&mut self) {
        self.file_stamp = self.vault_ops.path().and_then(crate::fsx::stamp);
    }

    /// Point the open note at its new location after `source` moved to
    /// `target`.
    ///
    /// Move, paste and rename all need this: the path, the title shown in the
    /// status bar and the on-disk stamp have to follow the file, otherwise
    /// autosave fires a conflict against the old path. `VaultOps` owns the
    /// path; the title and the stamp stay with the document.
    fn remap_open_path(&mut self, source: &Path, target: &Path) {
        if !self.vault_ops.remap_path(source, target) {
            return;
        }
        if let Some(path) = self.vault_ops.path() {
            self.name = file_name(path);
        }
        self.refresh_stamp();
    }

    /// Put the conflict question on screen, once per conflict.
    ///
    /// Driven from `render`: the answer comes back through a button or a key
    /// instead of blocking the frame, so the window keeps painting and the
    /// vault watcher keeps draining while the user decides. `conflict` stays
    /// set — autosave keeps refusing to write until the question is resolved —
    /// and `conflict_asked` keeps a repaint from asking twice.
    fn open_conflict_dialog(&mut self, cx: &mut Context<Self>) {
        if self.vault_ops.path().is_none() {
            self.conflict_resolved();
            return;
        }
        let name = self.name.clone();
        let lang = self.lang();
        self.dialog = Some(Dialog {
            kind: DialogKind::Conflict,
            title: lang.t("Файл изменён на диске", "File changed on disk"),
            message: match lang {
                crate::i18n::Lang::Ru => format!(
                    "«{name}» изменён другой программой.\
                     \n\nПерезаписать — записать мою версию на диск.\
                     \nПеречитать — взять файл с диска (несохранённые правки пропадут).\
                     \nСохранить как… — записать в другой файл."
                ),
                crate::i18n::Lang::En => format!(
                    "\"{name}\" was modified by another program.\
                     \n\nOverwrite — write your version to disk.\
                     \nReload — load the file from disk (unsaved edits will be lost).\
                     \nSave as… — write to a different file."
                ),
            },
            node: None,
        });
        cx.notify();
    }

    /// Apply the answer to the question on screen.
    fn answer_dialog(&mut self, answer: DialogAnswer, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        match (dialog.kind, answer) {
            (DialogKind::Conflict, DialogAnswer::Primary) => self.overwrite_conflict(),
            (DialogKind::Conflict, DialogAnswer::Secondary) => self.reload_from_disk(window, cx),
            (DialogKind::Conflict, DialogAnswer::SaveAs) => {
                self.save(true, window, cx);
            }
            (DialogKind::Conflict, DialogAnswer::Cancel) => {
                // Nothing is written and nothing is re-read: the buffer and
                // the file stay exactly as they were. Autosave keeps refusing
                // to overwrite, but the same conflict is not raised again — an
                // explicit Save still overwrites, as it always has.
                self.conflict_asked = true;
                self.toast(self.lang().t("Конфликт не разрешён", "Conflict unresolved"));
            }
            (DialogKind::Delete, DialogAnswer::Primary) => {
                if let Some(target) = dialog.node {
                    self.confirm_delete(target, window, cx);
                }
            }
            (DialogKind::Delete, _) => {}
        }
        self.restore_editor_focus(window, cx);
        cx.notify();
    }

    /// Keys while a question is on screen. Every key is consumed, so nothing
    /// typed at the modal reaches the document or the Vim layer.
    fn handle_dialog_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.dialog.as_ref() else {
            return;
        };
        if let Some(answer) = dialog.answer_for_key(&event.keystroke.key) {
            self.answer_dialog(answer, window, cx);
        }
    }

    /// Write the buffer over the file, as the user confirmed.
    ///
    /// Still `fsx::write_atomic`: the note is never truncated in place.
    fn overwrite_conflict(&mut self) {
        let Some(path) = self.vault_ops.path_buf() else {
            return;
        };
        let lang = self.lang();
        match crate::fsx::write_atomic(&path, &self.content) {
            Ok(()) => {
                self.saved = self.content.clone();
                self.dirty = false;
                self.conflict_resolved();
                self.refresh_stamp();
                self.persist_draft();
                self.toast(lang.t("Перезаписано", "Overwritten"));
            }
            Err(_) => self.toast(lang.t("Не удалось сохранить", "Failed to save")),
        }
    }

    /// Replace the buffer with the file on disk after the user chose so.
    fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.vault_ops.path_buf() else {
            return;
        };
        match fs::read_to_string(&path) {
            Ok(text) => {
                self.content = text.clone();
                self.saved = text.clone();
                self.content_generation += 1;
                self.dirty = false;
                self.conflict_resolved();
                self.vim.clear_history();
                self.last_edit_undo_at = None;
                self.find = None;
                self.vim_search_hl = false;
                self.vim_search_matches.clear();
                self.vim_search_current = 0;
                self.sync_live_search_highlights(cx);
                self.pending_preview_scroll_ratio = None;
                self.pending_editor_scroll_ratio = None;
                self.preview_scroll.set_offset(point(px(0.), px(0.)));
                self.refresh_stamp();
                self.editor
                    .update(cx, |state, cx| state.set_value(text, window, cx));
                self.sync_to_live_editor(Some(0..0), cx);
                self.textarea_stale = false;
                self.persist_draft();
                self.toast(self.lang().t("Перечитано с диска", "Reloaded from disk"));
            }
            Err(_) => self.toast(
                self.lang()
                    .t("Не удалось перечитать файл", "Failed to reload file"),
            ),
        }
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        self.persist_draft();
        cx.notify();
    }

    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.settings_window {
            if handle
                .update(cx, |_, window, _| {
                    window.activate_window();
                })
                .is_ok()
            {
                return;
            }
            self.settings_window = None;
        }
        let mdpad = cx.entity().downgrade();
        let kind = self.kind;
        let modules = self.modules.clone();
        let available_modules = self.available_modules.clone();
        let ui = self.config.ui.clone();
        let layout = self.config.layout.clone();
        let live_preview = self.config.editor.live_preview;
        let live_reveal = self.config.editor.live_reveal;
        let vim = self.config.editor.vim;
        let autosave = self.config.editor.autosave;
        let autosave_ms = self.config.editor.autosave_ms;
        let trash_delete = self.config.vault.delete == crate::config::DeleteMode::Trash;
        let module_options = self.config.options.clone();
        let enabled_modules = self.config.modules.enabled.clone();
        let warnings = self.warnings.clone();
        let vault = self
            .vault_ops
            .vault()
            .map(|vault| vault.root.display().to_string());
        let bounds = Bounds::centered(None, size(px(780.), px(620.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            kind: WindowKind::Dialog,
            ..Default::default()
        };
        self.settings_window = cx
            .open_window(options, move |window, cx| {
                cx.new(|cx| {
                    crate::settings::Settings::new(
                        mdpad,
                        kind,
                        modules,
                        available_modules,
                        vault,
                        module_options,
                        enabled_modules,
                        warnings,
                        ui,
                        layout,
                        live_preview,
                        live_reveal,
                        vim,
                        autosave,
                        autosave_ms,
                        trash_delete,
                        window,
                        cx,
                    )
                })
            })
            .ok();
    }

    pub fn set_theme(&mut self, kind: ThemeKind, cx: &mut Context<Self>) {
        self.transition += 1;
        self.kind = kind;
        self.reapply_theme(cx);
        self.persist_draft();
        cx.notify();
    }

    pub fn set_autosave(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.config.editor.autosave = enabled;
        if !enabled {
            self.autosave_since = None;
        }
        self.save_config();
        cx.notify();
    }

    pub fn set_autosave_ms(&mut self, ms: u64, cx: &mut Context<Self>) {
        self.config.editor.autosave_ms = ms.clamp(500, 10_000);
        self.save_config();
        cx.notify();
    }

    pub fn set_vault_delete(&mut self, trash: bool, cx: &mut Context<Self>) {
        self.config.vault.delete = if trash {
            crate::config::DeleteMode::Trash
        } else {
            crate::config::DeleteMode::Permanent
        };
        self.save_config();
        cx.notify();
    }

    fn load_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.flush_document() {
            self.restore_editor_focus(window, cx);
            cx.notify();
            return false;
        }
        let loaded = match fs::read_to_string(&path) {
            Ok(text) => {
                self.vim.clear_history();
                self.last_edit_undo_at = None;
                self.find = None;
                self.vim_search_hl = false;
                self.vim_search_matches.clear();
                self.vim_search_current = 0;
                self.sync_live_search_highlights(cx);
                self.pending_preview_scroll_ratio = None;
                self.pending_editor_scroll_ratio = None;
                self.preview_scroll.set_offset(point(px(0.), px(0.)));
                self.name = file_name(&path);
                self.file_stamp = crate::fsx::stamp(&path);
                self.conflict_resolved();
                // A question about the old document cannot survive the switch.
                self.dialog = None;
                self.vault_ops.set_path(Some(path));
                self.saved = text.clone();
                self.content = text;
                self.content_generation += 1;
                self.dirty = false;
                self.autosave_since = None;
                self.editor.update(cx, |state, cx| {
                    state.set_value(self.content.clone(), window, cx)
                });
                self.sync_to_live_editor(Some(0..0), cx);
                self.sync_live_widget_provider(cx);
                self.textarea_stale = false;
                self.persist_draft();
                // The draft must describe the document that is now open
                // before the old one is gone from memory.
                self.flush_draft();
                let lang = self.lang();
                let message = match lang {
                    crate::i18n::Lang::Ru => format!("Открыт {}", self.name),
                    crate::i18n::Lang::En => format!("Opened {}", self.name),
                };
                self.toast(message);
                true
            }
            Err(_) => {
                self.toast(
                    self.lang()
                        .t("Не удалось открыть файл", "Failed to open file"),
                );
                false
            }
        };
        self.restore_editor_focus(window, cx);
        cx.notify();
        loaded
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title(self.lang().t("Открыть файл", "Open file"))
            .add_filter("Markdown", &["md", "markdown", "mdown", "txt"]);
        if let Some(parent) = self.vault_ops.path().and_then(|path| path.parent()) {
            dialog = dialog.set_directory(parent);
        }
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                let file = dialog.pick_file().await;
                let _ = cx.update(|window, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        if let Some(file) = file {
                            let _ = this.load_path(file.path().to_path_buf(), window, cx);
                        } else {
                            this.restore_editor_focus(window, cx);
                        }
                    });
                });
            })
            .detach();
    }

    pub(crate) fn save(
        &mut self,
        save_as: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut saved_ok = false;
        if !save_as {
            if let Some(path) = self.vault_ops.path_buf() {
                if !self.conflict_asked && crate::fsx::changed_since(&path, self.file_stamp) {
                    self.conflict = true;
                    self.open_conflict_dialog(cx);
                    cx.notify();
                    return false;
                }
                let lang = self.lang();
                match crate::fsx::write_atomic(&path, &self.content) {
                    Ok(()) => {
                        self.saved = self.content.clone();
                        self.dirty = false;
                        self.autosave_since = None;
                        self.conflict_resolved();
                        self.file_stamp = crate::fsx::stamp(&path);
                        self.persist_draft();
                        self.toast(lang.t("Сохранено", "Saved"));
                        saved_ok = true;
                    }
                    Err(_) => self.toast(lang.t("Не удалось сохранить", "Failed to save")),
                }
                cx.notify();
                return saved_ok;
            }
        }

        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title(self.lang().t("Сохранить файл", "Save file"))
            .set_file_name(&self.name)
            .add_filter("Markdown", &["md", "markdown", "txt"]);
        if let Some(parent) = self.vault_ops.path().and_then(|path| path.parent()) {
            dialog = dialog.set_directory(parent);
        }
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                let file = dialog.save_file().await;
                let _ = cx.update(|window, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        if let Some(file) = file {
                            let path = file.path().to_path_buf();
                            match crate::fsx::write_atomic(&path, &this.content) {
                                Ok(()) => {
                                    this.name = file_name(&path);
                                    this.file_stamp = crate::fsx::stamp(&path);
                                    this.conflict_resolved();
                                    this.vault_ops.set_path(Some(path));
                                    this.saved = this.content.clone();
                                    this.dirty = false;
                                    this.autosave_since = None;
                                    this.persist_draft();
                                    // Save-as moved the note: the draft has to say so before
                                    // the next crash, or a restart reopens the old path.
                                    this.flush_draft();
                                    this.toast(this.lang().t("Сохранено", "Saved"));
                                }
                                Err(_) => this
                                    .toast(this.lang().t("Не удалось сохранить", "Failed to save")),
                            }
                        }
                        this.restore_editor_focus(window, cx);
                        cx.notify();
                    });
                });
            })
            .detach();
        false
    }

    pub fn open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut dialog =
            rfd::AsyncFileDialog::new().set_title(self.lang().t("Открыть папку", "Open folder"));
        if let Some(vault) = self.vault_ops.vault() {
            dialog = dialog.set_directory(&vault.root);
        }
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                let folder = dialog.pick_folder().await;
                let _ = cx.update(|window, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        if let Some(folder) = folder {
                            this.set_vault(folder.path().to_path_buf(), window, cx);
                        } else {
                            this.restore_editor_focus(window, cx);
                        }
                    });
                });
            })
            .detach();
    }

    pub fn set_vault_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.vault_ops.set_vault(&root);
        self.sync_live_widget_provider(cx);
        self.watch_vault(&root, cx);
        self.sidebar_open = true;
        self.persist_draft();
        let title = self.vault_ops.vault().map(Vault::title).unwrap_or_default();
        let lang = self.lang();
        self.toast(match lang {
            crate::i18n::Lang::Ru => format!("Хранилище: {title}"),
            crate::i18n::Lang::En => format!("Vault: {title}"),
        });
        cx.notify();
    }

    fn set_vault(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.set_vault_root(root, cx);
        self.restore_editor_focus(window, cx);
    }

    /// Focus the editor (or the root in Preview) from a window callback.
    pub fn restore_editor_focus(&self, window: &mut Window, cx: &mut App) {
        if self.mode == ViewMode::Preview {
            self.focus.focus(window, cx);
        } else {
            let handle = self.active_editor_focus_handle(cx);
            handle.focus(window, cx);
        }
    }

    fn request_editor_focus(&mut self, cx: &mut Context<Self>) {
        self.focus_pending = true;
        cx.notify();
    }

    /// Move a note or folder into another folder of the vault.
    pub fn move_node(
        &mut self,
        source: PathBuf,
        target_dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if source == target_dir || !source.exists() || !target_dir.is_dir() {
            return;
        }
        let lang = self.lang();
        if target_dir.starts_with(&source) {
            self.toast(lang.t(
                "Нельзя переместить папку внутрь себя",
                "Cannot move folder into itself",
            ));
            cx.notify();
            return;
        }
        let Some(name) = source.file_name().map(|name| name.to_owned()) else {
            return;
        };
        let destination = target_dir.join(name);
        if destination == source {
            return;
        }
        if destination.exists() {
            self.toast(lang.t(
                "Здесь уже есть файл с таким именем",
                "A file with that name already exists here",
            ));
            cx.notify();
            return;
        }
        if !self.flush_document() {
            cx.notify();
            return;
        }
        if self.vault_ops.move_entry(&source, &destination).is_err() {
            self.toast(lang.t("Не удалось переместить", "Failed to move"));
            cx.notify();
            return;
        }
        // `move_entry` follows the rename through the tree and the expanded
        // folders; only the open note's path is left for the document.
        self.remap_open_path(&source, &destination);
        if let Some(parent) = destination.parent() {
            self.vault_ops.mark_expanded(parent);
        }
        self.persist_draft();
        self.toast(match lang {
            crate::i18n::Lang::Ru => format!("Перемещено: {}", file_name(&destination)),
            crate::i18n::Lang::En => format!("Moved: {}", file_name(&destination)),
        });
        self.restore_editor_focus(window, cx);
        cx.notify();
    }

    /// Copy the selected node's path to the clipboard.
    pub fn copy_node_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let text = path.to_string_lossy().into_owned();
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        let lang = self.lang();
        self.toast(match lang {
            crate::i18n::Lang::Ru => format!("Путь скопирован: {}", file_name(&path)),
            crate::i18n::Lang::En => format!("Path copied: {}", file_name(&path)),
        });
        cx.notify();
    }

    /// Put a note or folder on the sidebar's internal clipboard.
    pub fn yank_node(&mut self, path: PathBuf, cut: bool, cx: &mut Context<Self>) {
        if !path.exists() {
            return;
        }
        let label = file_name(&path);
        let lang = self.lang();
        self.vault_ops.yank(path, cut);
        self.toast(format!(
            "{}: {label}",
            if cut {
                lang.t("Вырезано", "Cut")
            } else {
                lang.t("Скопировано", "Copied")
            }
        ));
        cx.notify();
    }

    /// Paste the sidebar clipboard into a folder.
    pub fn paste_node(&mut self, target_dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        let Some(clipboard) = self.vault_ops.clipboard().cloned() else {
            self.toast(lang.t("Буфер узлов пуст", "Node clipboard is empty"));
            cx.notify();
            return;
        };
        if !target_dir.is_dir() || !clipboard.path.exists() {
            return;
        }
        if target_dir.starts_with(&clipboard.path) {
            self.toast(lang.t(
                "Нельзя вставить папку внутрь себя",
                "Cannot paste folder into itself",
            ));
            cx.notify();
            return;
        }
        let destination = if clipboard.cut {
            target_dir.join(file_name(&clipboard.path))
        } else {
            unique_copy_path_in(&clipboard.path, &target_dir)
        };
        if destination.exists() {
            self.toast(lang.t(
                "Здесь уже есть файл с таким именем",
                "A file with that name already exists here",
            ));
            cx.notify();
            return;
        }
        if !self.flush_document() {
            cx.notify();
            return;
        }
        let result = if clipboard.cut {
            self.vault_ops.move_entry(&clipboard.path, &destination)
        } else {
            self.vault_ops.copy_entry(&clipboard.path, &destination)
        };
        if let Err(error) = result {
            self.toast(match lang {
                crate::i18n::Lang::Ru => format!("Не удалось вставить: {error}"),
                crate::i18n::Lang::En => format!("Failed to paste: {error}"),
            });
            cx.notify();
            return;
        }
        if clipboard.cut {
            let _ = self.vault_ops.take_clipboard();
            // The open note moved with the cut entry, so its path and stamp must move too.
            self.remap_open_path(&clipboard.path, &destination);
        }
        self.vault_ops.mark_expanded(&target_dir);
        self.persist_draft();
        let mut message = format!(
            "{}: {}",
            if clipboard.cut {
                lang.t("Перемещено", "Moved")
            } else {
                lang.t("Вставлено", "Pasted")
            },
            file_name(&destination)
        );
        if !clipboard.cut {
            let skipped = self.vault_ops.last_copy_skipped().len();
            if skipped > 0 {
                message.push_str(&match lang {
                    crate::i18n::Lang::Ru => format!(" (пропущено ссылок: {skipped})"),
                    crate::i18n::Lang::En => format!(" (skipped links: {skipped})"),
                });
            }
        }
        self.toast(message);
        self.restore_editor_focus(window, cx);
        cx.notify();
    }

    /// Duplicate a note or a whole folder next to itself.
    pub fn duplicate_node(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !path.exists() {
            return;
        }
        if !self.flush_document() {
            cx.notify();
            return;
        }
        let destination = unique_copy_path(&path);
        let result = self.vault_ops.copy_entry(&path, &destination);
        let lang = self.lang();
        match result {
            Ok(()) => {
                if let Some(parent) = destination.parent() {
                    self.vault_ops.mark_expanded(parent);
                }
                self.persist_draft();
                let skipped = self.vault_ops.last_copy_skipped().len();
                let mut message = match lang {
                    crate::i18n::Lang::Ru => format!("Скопировано: {}", file_name(&destination)),
                    crate::i18n::Lang::En => format!("Duplicated: {}", file_name(&destination)),
                };
                if skipped > 0 {
                    message.push_str(&match lang {
                        crate::i18n::Lang::Ru => format!(" (пропущено ссылок: {skipped})"),
                        crate::i18n::Lang::En => format!(" (skipped links: {skipped})"),
                    });
                }
                self.toast(message);
            }
            Err(error) => self.toast(match lang {
                crate::i18n::Lang::Ru => format!("Не удалось скопировать: {error}"),
                crate::i18n::Lang::En => format!("Failed to duplicate: {error}"),
            }),
        }
        self.restore_editor_focus(window, cx);
        cx.notify();
    }

    /// Ask before deleting a note or folder.
    ///
    /// The question is the in-app modal, so nothing blocks here: the window
    /// keeps painting while the user decides, and
    /// [`MdPad::answer_dialog`] runs `confirm_delete` on a "yes".
    pub fn delete_node(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !path.exists() {
            return;
        }
        let label = file_name(&path);
        let trash = self.config.vault.delete == crate::config::DeleteMode::Trash
            && self.vault_ops.contains(&path);
        let lang = self.lang();
        let hint = if trash {
            lang.t(
                "Заметка уйдёт в корзину хранилища",
                "The item will move to the vault trash",
            )
        } else {
            lang.t("Это действие необратимо", "This action cannot be undone")
        };
        self.dialog = Some(Dialog {
            kind: DialogKind::Delete,
            title: lang.t("Удалить", "Delete"),
            message: match lang {
                crate::i18n::Lang::Ru => format!("Удалить «{label}»? {hint}."),
                crate::i18n::Lang::En => format!("Delete \"{label}\"? {hint}."),
            },
            node: Some(DeleteTarget {
                path,
                is_dir,
                trash,
            }),
        });
        // The question is asked from a sidebar row or its menu, and its keys
        // are read by the root's capture handler: that handler only runs on the
        // path of the focused element, so the keyboard has to come back here.
        self.restore_editor_focus(window, cx);
        cx.notify();
    }

    /// Delete a node after the user confirmed it.
    ///
    /// `trash` comes from the question, not from the config: the modal can sit
    /// on screen while the setting changes underneath it, and the answer has to
    /// do what the hint promised.
    fn confirm_delete(
        &mut self,
        target: DeleteTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let DeleteTarget {
            path,
            is_dir,
            trash,
        } = target;
        if !path.exists() {
            return;
        }
        let label = file_name(&path);
        if !self.flush_document() {
            cx.notify();
            return;
        }
        let lang = self.lang();
        let trashed = match self.vault_ops.remove_entry(&path, is_dir, trash) {
            Ok(trashed) => trashed,
            Err(_) => {
                self.toast(lang.t("Не удалось удалить", "Failed to delete"));
                cx.notify();
                return;
            }
        };
        let current_deleted = self
            .vault_ops
            .path()
            .is_some_and(|current| current == path || current.starts_with(&path));
        // `remove_entry` drops the subtree and its expanded folders itself.
        if current_deleted {
            self.clear_document(window, cx);
        }
        self.persist_draft();
        match (trashed, lang) {
            (Some(_), crate::i18n::Lang::Ru) => self.toast(format!("В корзине: {label}")),
            (Some(_), crate::i18n::Lang::En) => self.toast(format!("Moved to trash: {label}")),
            (None, crate::i18n::Lang::Ru) => self.toast(format!("Удалено: {label}")),
            (None, crate::i18n::Lang::En) => self.toast(format!("Deleted: {label}")),
        }
        self.restore_editor_focus(window, cx);
        cx.notify();
    }

    fn clear_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vault_ops.set_path(None);
        self.file_stamp = None;
        self.conflict_resolved();
        self.dialog = None;
        self.name = "untitled.md".to_owned();
        self.content.clear();
        self.saved.clear();
        self.content_generation += 1;
        self.dirty = false;
        self.vim.clear_history();
        self.editor.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.sync_to_live_editor(Some(0..0), cx);
        self.textarea_stale = false;
    }

    pub fn refresh_vault(&mut self) {
        self.vault_ops.refresh();
    }

    /// Start, or restart, the recursive watch on `root`.
    ///
    /// A refusal (no inotify, a root that vanished, a platform without a
    /// backend) is not fatal: the manual refresh stays and the reason goes to
    /// `warnings`, where Settings shows it.
    fn watch_vault(&mut self, root: &Path, cx: &mut Context<Self>) {
        // Cancels the previous drain before its watcher goes away.
        self.watcher_task = None;
        self.watcher = match VaultWatcher::start(root) {
            Ok(watcher) => Some(std::sync::Arc::new(watcher)),
            Err(error) => {
                let msg = match self.lang() {
                    crate::i18n::Lang::Ru => {
                        format!("Наблюдение за хранилищем недоступно: {error}")
                    }
                    crate::i18n::Lang::En => format!("Vault file watcher unavailable: {error}"),
                };
                self.warnings.push(msg);
                None
            }
        };
        let Some(watcher) = self.watcher.clone() else {
            return;
        };
        // The task holds a weak handle: when the vault is replaced or the
        // window closes, the watcher drops, its `Drop` wakes this task one
        // last time and the upgrade fails, so the task ends by itself.
        let weak = std::sync::Arc::downgrade(&watcher);
        let wakeup = watcher.wakeup();
        self.watcher_task = Some(cx.spawn(async move |this, cx| loop {
            wakeup.wait().await;
            let Some(watcher) = weak.upgrade() else {
                break;
            };
            let batch = watcher.take_pending();
            drop(watcher);
            if batch.is_empty() {
                continue;
            }
            if this
                .update(cx, |this, cx| this.apply_watched_changes(&batch, cx))
                .is_err()
            {
                break;
            }
        }));
    }

    /// Patch the vault tree from a batch of external changes.
    ///
    /// Only the tree moves. The open note is never opened, re-read or written
    /// here: an external edit to it still has to pass `file_stamp` in
    /// `save_silently` and ends in the Yes/No/Cancel dialog.
    fn apply_watched_changes(&mut self, batch: &[PathBuf], cx: &mut Context<Self>) {
        if self.vault_ops.apply_external(batch) {
            cx.notify();
        }
    }

    pub fn open_note(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault_ops.path() == Some(path.as_path()) {
            return;
        }
        self.load_path(path, window, cx);
    }

    pub fn new_note(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !dir.is_dir() {
            return;
        }
        if !self.flush_document() {
            cx.notify();
            return;
        }
        let lang = self.lang();
        match self.vault_ops.create_note(&dir, lang.t("Заметка", "Note")) {
            Ok(path) => {
                if self.mode == ViewMode::Preview {
                    self.mode = ViewMode::Edit;
                }
                if self.load_path(path.clone(), window, cx) {
                    self.toast(match lang {
                        crate::i18n::Lang::Ru => format!("Создана {}", file_name(&path)),
                        crate::i18n::Lang::En => format!("Created {}", file_name(&path)),
                    });
                    self.persist_draft();
                    cx.notify();
                }
            }
            Err(_) => {
                self.toast(lang.t("Не удалось создать заметку", "Failed to create note"));
                cx.notify();
            }
        }
    }

    pub fn new_folder(&mut self, dir: PathBuf, _window: &mut Window, cx: &mut Context<Self>) {
        if !dir.is_dir() {
            return;
        }
        let lang = self.lang();
        match self
            .vault_ops
            .create_folder(&dir, lang.t("Новая папка", "New folder"))
        {
            Ok(_) => {
                self.persist_draft();
                self.toast(lang.t("Папка создана", "Folder created"));
                cx.notify();
            }
            Err(_) => {
                self.toast(lang.t("Не удалось создать папку", "Failed to create folder"));
                cx.notify();
            }
        }
    }

    pub fn rename_state(&self) -> Option<(PathBuf, Entity<InputState>)> {
        self.rename
            .as_ref()
            .map(|rename| (rename.path.clone(), rename.input.clone()))
    }

    pub fn begin_rename(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_focus = false;
        self.sidebar_pending_g = false;
        let name = if is_dir {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        } else {
            path.file_stem()
                .map(|name| name.to_string_lossy().into_owned())
        }
        .unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let focus_input = input.clone();
        window.defer(cx, move |window, cx| {
            let handle = focus_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
            focus_input.update(cx, |state, cx| state.select_all(window, cx));
        });
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => this.commit_rename(cx),
            InputEvent::Blur => this.cancel_rename(cx),
            _ => {}
        });
        self.rename = Some(RenameState {
            path,
            is_dir,
            input,
        });
        self.rename_subscription = Some(subscription);
        cx.notify();
    }

    pub fn commit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        self.rename_subscription = None;
        let lang = self.lang();
        let value = rename.input.read(cx).value().trim().to_owned();
        if value.is_empty() || value == "." || value == ".." || value.contains(['/', '\\']) {
            self.toast(lang.t("Недопустимое имя", "Invalid name"));
            self.request_editor_focus(cx);
            cx.notify();
            return;
        }
        let old = rename.path;
        let Some(parent) = old.parent() else {
            self.toast(lang.t("Не удалось переименовать", "Failed to rename"));
            self.request_editor_focus(cx);
            cx.notify();
            return;
        };
        let new = if rename.is_dir {
            parent.join(&value)
        } else {
            let extension = old
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("md");
            parent.join(format!("{value}.{extension}"))
        };
        if new == old {
            self.request_editor_focus(cx);
            cx.notify();
            return;
        }
        if new.exists() {
            self.toast(lang.t("Такое имя уже занято", "That name is already taken"));
            self.request_editor_focus(cx);
            cx.notify();
            return;
        }
        if self.vault_ops.move_entry(&old, &new).is_err() {
            self.toast(lang.t("Не удалось переименовать", "Failed to rename"));
            self.request_editor_focus(cx);
            cx.notify();
            return;
        }

        self.remap_open_path(&old, &new);
        // `move_entry` already moved the tree and the expanded folders.
        self.persist_draft();
        self.toast(match lang {
            crate::i18n::Lang::Ru => format!("Переименовано в {}", file_name(&new)),
            crate::i18n::Lang::En => format!("Renamed to {}", file_name(&new)),
        });
        self.request_editor_focus(cx);
        cx.notify();
    }

    pub fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.rename.take().is_some() {
            self.rename_subscription = None;
            self.request_editor_focus(cx);
            cx.notify();
        }
    }

    pub fn set_sidebar_width(&mut self, width: f32, cx: &mut Context<Self>) {
        self.sidebar_drag_width = None;
        let width = crate::config::LayoutConfig::clamp_sidebar_width(width.round());
        if (width - self.config.layout.sidebar_width).abs() < 0.5 {
            return;
        }
        self.config.layout.sidebar_width = width;
        // A dragged width is a user edit: keep it in the user's config and
        // pin it, or the next reload would put the preset's width back.
        self.user.layout.sidebar_width = width;
        self.user.pinned.layout.sidebar_width = Some(width);
        self.save_config();
        cx.notify();
    }

    /// During a sidebar drag only the visible edge moves: the panel content
    /// keeps its old width, so the tree is not re-laid out on every pixel.
    pub fn preview_sidebar_width(&mut self, width: f32, cx: &mut Context<Self>) {
        let width = crate::config::LayoutConfig::clamp_sidebar_width(width.round());
        if self.sidebar_drag_width == Some(width) {
            return;
        }
        self.sidebar_drag_width = Some(width);
        cx.notify();
    }

    /// Commit the width once the mouse is released and reflow the panel once.
    pub fn commit_sidebar_width(&mut self, cx: &mut Context<Self>) {
        if let Some(width) = self.sidebar_drag_width.take() {
            self.set_sidebar_width(width, cx);
        }
    }

    /// Flip a Markdown task marker (`[ ]` <-> `[x]`) at the given byte
    /// offset in the source. Called by clickable checkboxes in the preview.
    pub fn toggle_task_checkbox(
        &mut self,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.editor.read(cx).value().to_string();
        let bytes = text.as_bytes();
        if bytes.get(offset) != Some(&b'[') || bytes.get(offset + 2) != Some(&b']') {
            return;
        }
        let checked = match bytes.get(offset + 1) {
            Some(b'x' | b'X') => true,
            Some(b' ') => false,
            _ => return,
        };
        let (selection, scroll) = {
            let state = self.editor.read(cx);
            (state.selected_range(), state.scroll_offset())
        };
        let mut updated = text;
        updated.replace_range(offset + 1..offset + 2, if checked { " " } else { "x" });
        self.vim_push_undo(cx);
        self.last_edit_undo_at = None;
        self.suppress_typing_undo = true;
        self.content = updated.clone();
        self.editor.update(cx, |state, cx| {
            state.replace_all(updated.clone(), window, cx);
            state.set_selected_range(
                selection.start.min(updated.len())..selection.end.min(updated.len()),
                cx,
            );
            state.set_scroll_offset(scroll, cx);
        });
        self.sync_to_live_editor(None, cx);
        self.suppress_typing_undo = false;
        self.document_changed(cx);
        cx.notify();
    }

    /// Insert a Markdown snippet at the editor selection and keep the caret
    /// after it.
    pub fn insert_markdown(&mut self, snippet: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (selection, scroll, text) = if self.uses_live_editor() {
            let state = self.live_editor.read(cx);
            (
                state.selected_range(),
                gpui_kit::point(px(0.), px(0.)),
                state.value().to_owned(),
            )
        } else {
            let state = self.editor.read(cx);
            (
                state.selected_range(),
                state.scroll_offset(),
                state.value().to_string(),
            )
        };
        let start = selection.start.min(text.len());
        let end = selection.end.min(text.len());
        let mut updated = text;
        updated.replace_range(start..end, snippet);
        let caret = start + snippet.len();
        self.vim_push_undo(cx);
        self.last_edit_undo_at = None;
        self.suppress_typing_undo = true;
        self.content = updated.clone();
        if self.uses_live_editor() {
            let scroll_top = self.live_editor.read(cx).list_state().logical_scroll_top();
            self.sync_to_live_editor(Some(caret..caret), cx);
            self.live_editor.update(cx, |state, _| {
                state.list_state().scroll_to(scroll_top);
            });
            self.textarea_stale = true;
        } else {
            self.editor.update(cx, |state, cx| {
                state.replace_all(updated, window, cx);
                state.set_selected_range(caret..caret, cx);
                state.set_scroll_offset(scroll, cx);
            });
            self.sync_to_live_editor(Some(caret..caret), cx);
        }
        self.suppress_typing_undo = false;
        self.document_changed(cx);
        cx.notify();
    }

    /// Save a clipboard image into the vault and insert its Markdown link.
    pub fn paste_image(
        &mut self,
        image: &Image,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let lang = self.lang();
        let Some(note) = self.vault_ops.path_buf() else {
            self.toast(lang.t("Сначала сохраните заметку", "Save the note first"));
            cx.notify();
            return false;
        };
        let vault = self.vault().map(|vault| vault.root.clone());
        match crate::images::save_asset(
            &self.config.images,
            Some(&note),
            vault.as_deref(),
            &image.bytes,
            image.format,
            None,
        ) {
            Ok(asset) => {
                self.insert_markdown(&format!("![]({})", asset.link), window, cx);
                true
            }
            Err(error) => {
                self.toast(match lang {
                    crate::i18n::Lang::Ru => format!("Не удалось сохранить картинку: {error}"),
                    crate::i18n::Lang::En => format!("Failed to save image: {error}"),
                });
                cx.notify();
                false
            }
        }
    }

    /// Copy dropped image files into the vault and insert their links.
    pub fn drop_image_paths(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let Some(note) = self.vault_ops.path_buf() else {
            self.toast(lang.t("Сначала сохраните заметку", "Save the note first"));
            cx.notify();
            return;
        };
        let vault = self.vault().map(|vault| vault.root.clone());
        let mut links = Vec::new();
        let mut failed = 0usize;
        for path in paths {
            if !crate::images::is_image_path(path) {
                continue;
            }
            match crate::images::import_asset(
                &self.config.images,
                Some(&note),
                vault.as_deref(),
                path,
            ) {
                Ok(asset) => links.push(asset.link),
                Err(_) => failed += 1,
            }
        }
        if links.is_empty() {
            if failed > 0 {
                self.toast(lang.t("Не удалось скопировать картинки", "Failed to copy images"));
                cx.notify();
            }
            return;
        }
        let snippet = links
            .iter()
            .map(|link| format!("![]({link})"))
            .collect::<Vec<_>>()
            .join("\n");
        self.insert_markdown(&snippet, window, cx);
        if failed > 0 {
            self.toast(match lang {
                crate::i18n::Lang::Ru => format!("Не удалось скопировать {failed} картинок"),
                crate::i18n::Lang::En => format!("Failed to copy {failed} images"),
            });
            cx.notify();
        }
    }

    pub fn format(&mut self, action: FormatAction, window: &mut Window, cx: &mut Context<Self>) {
        let (selection, scroll, mut text) = if self.uses_live_editor() {
            let state = self.live_editor.read(cx);
            (
                state.selected_range(),
                gpui_kit::point(px(0.), px(0.)),
                state.value().to_owned(),
            )
        } else {
            let state = self.editor.read(cx);
            (
                state.selected_range(),
                state.scroll_offset(),
                state.value().to_string(),
            )
        };
        let range = format::apply(&mut text, selection, action);
        self.vim_push_undo(cx);
        self.last_edit_undo_at = None;
        self.suppress_typing_undo = true;
        self.content = text.clone();
        if self.uses_live_editor() {
            let scroll_top = self.live_editor.read(cx).list_state().logical_scroll_top();
            self.sync_to_live_editor(Some(range), cx);
            self.live_editor.update(cx, |state, _| {
                state.list_state().scroll_to(scroll_top);
            });
            self.textarea_stale = true;
            self.restore_editor_focus(window, cx);
        } else {
            self.editor.update(cx, |state, cx| {
                state.replace_all(text, window, cx);
                state.set_selected_range(range.clone(), cx);
                state.set_scroll_offset(scroll, cx);
            });
            self.sync_to_live_editor(Some(range), cx);
        }
        self.suppress_typing_undo = false;
        self.document_changed(cx);
        cx.notify();
    }

    pub fn open_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_open.is_some() {
            self.quick_open = None;
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        let placeholder = self.lang().t("Перейти к заметке…", "Go to note…");
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let focus_input = input.clone();
        window.defer(cx, move |window, cx| {
            let handle = focus_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        });
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(state) = this.quick_open.as_mut() {
                    state.selected = 0;
                }
                cx.notify();
            }
        });
        self.quick_open = Some(QuickOpenState {
            input,
            selected: 0,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub fn find_highlight(&self) -> Option<(&[(usize, usize)], usize)> {
        if let Some(state) = self.find.as_ref() {
            return Some((state.matches.as_slice(), state.current));
        }
        if self.config.editor.vim && !self.vim_search_matches.is_empty() {
            return Some((self.vim_search_matches.as_slice(), self.vim_search_current));
        }
        None
    }

    pub fn find_query(&self, cx: &App) -> Option<(String, usize)> {
        if let Some(state) = self.find.as_ref() {
            let query = state.input.read(cx).value().to_string();
            return if query.is_empty() {
                None
            } else {
                Some((query, state.current))
            };
        }
        if self.config.editor.vim && !self.vim_search_matches.is_empty() {
            let query = if self.vim.mode() == VimMode::Command && self.vim.command().is_search() {
                self.vim.command().text().to_owned()
            } else if self.vim_search_hl {
                self.vim.search().unwrap_or_default().to_owned()
            } else {
                String::new()
            };
            if !query.is_empty() {
                return Some((query, self.vim_search_current));
            }
        }
        None
    }

    /// Active Vim search match count `(current_index, total_matches)` when a
    /// search highlight or live `/` / `?` query is active.
    pub fn vim_search_count(&self) -> Option<(usize, usize)> {
        if !self.config.editor.vim {
            return None;
        }
        let searching = (self.vim.mode() == VimMode::Command
            && self.vim.command().is_search()
            && !self.vim.command().text().is_empty())
            || (self.vim_search_hl && self.vim.search().is_some_and(|s| !s.is_empty()));
        searching.then_some((self.vim_search_current, self.vim_search_matches.len()))
    }

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.config.editor.vim {
            return;
        }
        self.quick_open = None;
        self.vault_search = None;
        let placeholder = self.lang().t("Найти в заметке…", "Find in note…");
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let focus_input = input.clone();
        window.defer(cx, move |window, cx| {
            let handle = focus_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        });
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.refresh_find_matches(cx);
                this.sync_live_search_highlights(cx);
                if let Some(state) = this.find.as_ref() {
                    if let Some(&(start, end)) = state.matches.get(state.current) {
                        if this.uses_live_editor() {
                            this.live_editor.update(cx, |editor, cx| {
                                editor.set_selected_range(start..end, cx);
                            });
                        } else {
                            this.editor.update(cx, |editor, cx| {
                                editor.set_selected_range(start..end, cx);
                            });
                        }
                    }
                }
                cx.notify();
            }
        });
        self.find = Some(FindState {
            input,
            matches: Vec::new(),
            current: 0,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            self.sync_live_search_highlights(cx);
            self.restore_editor_focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn sync_live_search_highlights(&self, cx: &mut Context<Self>) {
        let (matches, current) = match self.find_highlight() {
            Some((ranges, cur)) => (
                ranges.iter().map(|&(s, e)| s..e).collect(),
                (!ranges.is_empty()).then_some(cur),
            ),
            None => (Vec::new(), None),
        };
        self.live_editor.update(cx, |editor, cx| {
            editor.set_search_highlights(matches, current, cx);
        });
    }

    fn refresh_find_matches(&mut self, cx: &App) {
        let Some(state) = self.find.as_mut() else {
            return;
        };
        let query = state.input.read(cx).value().to_string();
        state.matches = find_case_insensitive_ranges(&self.content, &query);
        state.current = 0;
    }

    fn step_find(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(state) = self.find.as_mut() else {
            return;
        };
        if state.matches.is_empty() {
            return;
        }
        let len = state.matches.len();
        state.current = if forward {
            (state.current + 1) % len
        } else if state.current == 0 {
            len - 1
        } else {
            state.current - 1
        };
        let (start, end) = state.matches[state.current];
        self.sync_live_search_highlights(cx);
        if self.uses_live_editor() {
            self.live_editor.update(cx, |editor, cx| {
                editor.set_selected_range(start..end, cx);
            });
        } else {
            self.editor.update(cx, |editor, cx| {
                editor.set_selected_range(start..end, cx);
            });
        }
        cx.notify();
    }

    fn handle_find_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        if key == "escape" {
            self.close_find(window, cx);
            return true;
        }
        if key == "enter" || key == "f3" {
            self.step_find(!shift, cx);
            return true;
        }
        if self.parsed_keymap.action_for(&event.keystroke) == Some(KeyAction::Find) {
            self.close_find(window, cx);
            return true;
        }
        false
    }

    fn render_find(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.find.as_ref()?;
        let input = state.input.clone();
        let total = state.matches.len();
        let counter = if total == 0 {
            "0".to_owned()
        } else {
            format!("{}/{}", state.current + 1, total)
        };
        let colors = Theme::global(cx).colors;
        let ui = self.config.ui.clone();
        let small = ui.small();

        Some(
            div()
                .debug_selector(|| "find-bar".to_owned())
                .absolute()
                .top(px(46.))
                .right(px(16.))
                .flex()
                .items_center()
                .gap_1()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(ui.radius))
                .border_1()
                .border_color(colors.border)
                .bg(colors.popover)
                .text_color(colors.popover_foreground)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .child(
                    div()
                        .w(px(220.))
                        .child(Input::new(&input).small().appearance(false).w_full()),
                )
                .child(
                    div()
                        .w(px(44.))
                        .text_center()
                        .text_size(px(small))
                        .font_family(ui.mono_font_family.clone())
                        .text_color(colors.muted_foreground)
                        .child(counter),
                )
                .child(
                    Button::new("find-prev")
                        .ghost()
                        .small()
                        .compact()
                        .label("↑")
                        .on_click(cx.listener(|this, _, _, cx| this.step_find(false, cx))),
                )
                .child(
                    Button::new("find-next")
                        .ghost()
                        .small()
                        .compact()
                        .label("↓")
                        .on_click(cx.listener(|this, _, _, cx| this.step_find(true, cx))),
                )
                .child(
                    Button::new("find-close")
                        .ghost()
                        .small()
                        .compact()
                        .label("×")
                        .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                )
                .into_any_element(),
        )
    }

    pub fn open_vault_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.config.editor.vim {
            return;
        }
        self.open_vault_search_with_query(None, window, cx);
    }

    pub(crate) fn open_vault_search_with_query(
        &mut self,
        initial: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vault_search.is_some() && initial.is_none() {
            self.close_vault_search(window, cx);
            return;
        }
        self.quick_open = None;
        self.find = None;
        let initial_value = initial.map(str::to_owned);
        let placeholder = self
            .lang()
            .t("Поиск по тексту хранилища…", "Search across vault…");
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(placeholder);
            if let Some(ref query) = initial_value {
                state.set_value(query.clone(), window, cx);
            }
            state
        });
        let focus_input = input.clone();
        window.defer(cx, move |window, cx| {
            let handle = focus_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        });
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.refresh_vault_search(cx);
                cx.notify();
            }
        });
        self.vault_search = Some(VaultSearchState {
            input,
            selected: 0,
            results: Vec::new(),
            _subscription: subscription,
        });
        if initial_value.is_some() {
            self.refresh_vault_search(cx);
        }
        cx.notify();
    }

    fn close_vault_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault_search.take().is_some() {
            self.restore_editor_focus(window, cx);
            cx.notify();
        }
    }

    fn refresh_vault_search(&mut self, cx: &App) {
        let Some(state) = self.vault_search.as_mut() else {
            return;
        };
        let query = state.input.read(cx).value().trim().to_owned();
        state.selected = 0;
        if query.is_empty() {
            state.results.clear();
            return;
        }
        let Some(vault) = self.vault_ops.vault() else {
            state.results.clear();
            return;
        };
        let mut files = Vec::new();
        collect_vault_files(&vault.children, &vault.root, &mut files);
        let mut hits = Vec::new();
        for (name, rel, path) in files {
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let mut offset = 0usize;
            for (line_idx, line) in text.split_inclusive('\n').enumerate() {
                if !find_case_insensitive_ranges(line, &query).is_empty() {
                    let trimmed = line.trim();
                    let snippet = if trimmed.chars().count() > 72 {
                        let head: String = trimmed.chars().take(72).collect();
                        format!("{head}…")
                    } else {
                        trimmed.to_owned()
                    };
                    hits.push(VaultSearchHit {
                        name: name.clone(),
                        rel: rel.clone(),
                        path: path.clone(),
                        line: line_idx + 1,
                        line_offset: offset,
                        snippet,
                    });
                    if hits.len() >= 40 {
                        state.results = hits;
                        return;
                    }
                }
                offset += line.len();
            }
        }
        state.results = hits;
    }

    fn open_vault_hit(&mut self, hit: VaultSearchHit, window: &mut Window, cx: &mut Context<Self>) {
        self.vault_search = None;
        self.open_note(hit.path, window, cx);
        let offset = hit.line_offset.min(self.content.len());
        self.editor.update(cx, |editor, cx| {
            editor.set_selected_range(offset..offset, cx);
        });
        self.restore_editor_focus(window, cx);
        cx.notify();
    }

    fn handle_vault_search_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control;
        if key == "escape"
            || self.parsed_keymap.action_for(&event.keystroke) == Some(KeyAction::SearchVault)
        {
            self.close_vault_search(window, cx);
            return true;
        }
        if key == "up" || (ctrl && key == "k") {
            if let Some(state) = self.vault_search.as_mut() {
                state.selected = state.selected.saturating_sub(1);
                cx.notify();
            }
            return true;
        }
        if key == "down" || (ctrl && key == "j") {
            if let Some(state) = self.vault_search.as_mut() {
                let max = state.results.len().saturating_sub(1);
                state.selected = (state.selected + 1).min(max);
                cx.notify();
            }
            return true;
        }
        if key == "enter" {
            let hit = self
                .vault_search
                .as_ref()
                .and_then(|state| state.results.get(state.selected).cloned());
            if let Some(hit) = hit {
                self.open_vault_hit(hit, window, cx);
            } else {
                self.close_vault_search(window, cx);
            }
            return true;
        }
        false
    }

    fn render_vault_search(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.vault_search.as_ref()?;
        let input = state.input.clone();
        let selected = state.selected;
        let query_empty = input.read(cx).value().trim().is_empty();
        let results = state.results.clone();
        let colors = Theme::global(cx).colors;
        let tokens = Tokens::get(cx);
        let ui = self.config.ui.clone();
        let regular = ui.regular();
        let small = ui.small();

        let lang = self.lang();
        let mut list = div().flex().flex_col().py(px(4.));
        if query_empty {
            list = list.child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(small))
                    .text_color(colors.muted_foreground)
                    .child(lang.t(
                        "Введите текст для поиска по заметкам",
                        "Type to search across notes",
                    )),
            );
        } else if results.is_empty() {
            list = list.child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(small))
                    .text_color(colors.muted_foreground)
                    .child(lang.t("Совпадений не найдено", "No matches found")),
            );
        } else {
            for (ix, hit) in results.into_iter().take(12).enumerate() {
                let is_selected = ix == selected;
                let fg = if is_selected {
                    tokens.select_fg
                } else {
                    colors.foreground
                };
                let sub_fg = if is_selected {
                    tokens.select_fg
                } else {
                    colors.muted_foreground
                };
                let click_hit = hit.clone();
                list = list.child(
                    div()
                        .id(format!("vault-search-row-{ix}"))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px(px(12.))
                        .py(px(6.))
                        .cursor_pointer()
                        .when(is_selected, |row| row.bg(tokens.select_bg))
                        .hover(|style| style.bg(colors.accent))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.open_vault_hit(click_hit.clone(), window, cx);
                            }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(regular))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child(format!("{}:{}", hit.name, hit.line)),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(small))
                                        .font_family(ui.mono_font_family.clone())
                                        .text_color(sub_fg)
                                        .child(hit.rel),
                                ),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(small))
                                .font_family(ui.mono_font_family.clone())
                                .text_color(sub_fg)
                                .child(hit.snippet),
                        ),
                );
            }
        }

        let card = div()
            .debug_selector(|| "vault-search".to_owned())
            .flex()
            .flex_col()
            .w(px(620.))
            .mt(px(64.))
            .rounded(px(ui.radius))
            .border_1()
            .border_color(colors.border)
            .bg(colors.popover)
            .text_color(colors.popover_foreground)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .child(Input::new(&input).small().appearance(false).w_full()),
            )
            .child(div().w_full().h(px(1.)).bg(colors.border))
            .child(list);

        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .bg(hsla(0., 0., 0., 0.35))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_vault_search(window, cx)),
                )
                .child(card)
                .into_any_element(),
        )
    }

    fn close_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_open.take().is_some() {
            self.restore_editor_focus(window, cx);
            cx.notify();
        }
    }

    fn quick_open_matches(&self, cx: &App) -> Vec<(String, String, PathBuf)> {
        let Some(state) = &self.quick_open else {
            return Vec::new();
        };
        let query = state.input.read(cx).value().trim().to_lowercase();
        let Some(vault) = self.vault_ops.vault() else {
            return Vec::new();
        };
        fn collect(
            nodes: &[crate::vault::Node],
            root: &Path,
            out: &mut Vec<(String, String, PathBuf)>,
        ) {
            for node in nodes {
                if node.is_dir {
                    collect(&node.children, root, out);
                } else {
                    let rel = node
                        .path
                        .strip_prefix(root)
                        .unwrap_or(&node.path)
                        .to_string_lossy()
                        .into_owned();
                    out.push((node.name.clone(), rel, node.path.clone()));
                }
            }
        }
        let mut all = Vec::new();
        collect(&vault.children, &vault.root, &mut all);
        if !query.is_empty() {
            all.retain(|(name, rel, _)| {
                name.to_lowercase().contains(&query) || rel.to_lowercase().contains(&query)
            });
            all.sort_by_cached_key(|(name, rel, _)| {
                let name_lower = name.to_lowercase();
                let tier = if name_lower == query {
                    0u8
                } else if name_lower.starts_with(&query) {
                    1
                } else if name_lower.contains(&query) {
                    2
                } else {
                    3
                };
                (tier, rel.to_lowercase())
            });
        }
        all.truncate(16);
        all
    }

    fn handle_quick_open_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control;
        if key == "escape"
            || self.parsed_keymap.action_for(&event.keystroke) == Some(KeyAction::QuickOpen)
        {
            self.close_quick_open(window, cx);
            return true;
        }
        let matches = self.quick_open_matches(cx);
        if key == "up" || (ctrl && key == "k") {
            if let Some(state) = self.quick_open.as_mut() {
                state.selected = state.selected.saturating_sub(1);
                cx.notify();
            }
            return true;
        }
        if key == "down" || (ctrl && key == "j") {
            if let Some(state) = self.quick_open.as_mut() {
                let max = matches.len().saturating_sub(1);
                state.selected = (state.selected + 1).min(max);
                cx.notify();
            }
            return true;
        }
        if key == "enter" {
            let selected = self
                .quick_open
                .as_ref()
                .map(|state| state.selected)
                .unwrap_or(0);
            if let Some((_, _, path)) = matches.get(selected).cloned() {
                self.quick_open = None;
                self.open_note(path, window, cx);
                self.restore_editor_focus(window, cx);
                cx.notify();
            } else {
                self.close_quick_open(window, cx);
            }
            return true;
        }
        false
    }

    fn render_quick_open(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.quick_open.as_ref()?;
        let input = state.input.clone();
        let selected = state.selected;
        let matches = self.quick_open_matches(cx);
        let colors = Theme::global(cx).colors;
        let tokens = Tokens::get(cx);
        let ui = self.config.ui.clone();
        let regular = ui.regular();
        let small = ui.small();

        let lang = self.lang();
        let mut list = div().flex().flex_col().py(px(4.));
        if matches.is_empty() {
            list = list.child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(small))
                    .text_color(colors.muted_foreground)
                    .child(if self.vault_ops.vault().is_some() {
                        lang.t("Ничего не найдено", "Nothing found")
                    } else {
                        lang.t("Папка заметок не открыта", "No vault folder open")
                    }),
            );
        } else {
            for (ix, (name, rel, path)) in matches.into_iter().enumerate() {
                let is_selected = ix == selected;
                let fg = if is_selected {
                    tokens.select_fg
                } else {
                    colors.foreground
                };
                let sub_fg = if is_selected {
                    tokens.select_fg
                } else {
                    colors.muted_foreground
                };
                list = list.child(
                    div()
                        .id(format!("quick-open-row-{ix}"))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px(px(12.))
                        .py(px(6.))
                        .cursor_pointer()
                        .when(is_selected, |row| row.bg(tokens.select_bg))
                        .hover(|style| style.bg(colors.accent))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.quick_open = None;
                                this.open_note(path.clone(), window, cx);
                                this.restore_editor_focus(window, cx);
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(regular))
                                .text_color(fg)
                                .child(name),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(small))
                                .font_family(ui.mono_font_family.clone())
                                .text_color(sub_fg)
                                .child(rel),
                        ),
                );
            }
        }

        let card = div()
            .debug_selector(|| "quick-open".to_owned())
            .flex()
            .flex_col()
            .w(px(520.))
            .mt(px(64.))
            .rounded(px(ui.radius))
            .border_1()
            .border_color(colors.border)
            .bg(colors.popover)
            .text_color(colors.popover_foreground)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .child(Input::new(&input).small().appearance(false).w_full()),
            )
            .child(div().w_full().h(px(1.)).bg(colors.border))
            .child(list);

        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .bg(hsla(0., 0., 0., 0.35))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_quick_open(window, cx)),
                )
                .child(card)
                .into_any_element(),
        )
    }

    /// The modal layer: a dimmed backdrop plus the question card.
    ///
    /// Drawn as the last child of the root, so it covers every module slot
    /// without any of them knowing about it. A click on the backdrop means
    /// "Отмена"; the card swallows its own clicks so only the buttons answer.
    fn render_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let colors = Theme::global(cx).colors;
        let ui = self.config.ui.clone();
        let radius = ui.radius;
        let title = dialog.title.to_owned();
        let lines: Vec<String> = dialog
            .message
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| line.to_owned())
            .collect();
        let kind = dialog.kind();
        let lang = self.lang();
        let mut row = div().flex().items_center().justify_end().gap_2();
        for (index, button) in dialog.buttons_for(lang).iter().enumerate() {
            let answer = button.answer;
            let mut element = Button::new(format!("dialog-button-{index}"))
                .label(format!("{} ({})", button.label, Dialog::key_hint(button)))
                .small()
                .on_click(
                    cx.listener(move |this, _, window, cx| this.answer_dialog(answer, window, cx)),
                );
            element = match (kind, answer) {
                (DialogKind::Delete, DialogAnswer::Primary) => element.danger(),
                (_, DialogAnswer::Primary) => element.primary(),
                _ => element,
            };
            row = row.child(
                div()
                    .debug_selector(move || format!("dialog-button-{index}"))
                    .child(element),
            );
        }

        let mut card = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(460.))
            .p_5()
            .rounded(px(radius))
            .border_1()
            .border_color(colors.border)
            .bg(colors.popover)
            .text_color(colors.popover_foreground)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .text_size(px(ui.regular() + 2.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            );
        for line in lines {
            card = card.child(div().text_size(px(ui.regular())).child(line));
        }

        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., 0.4))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.answer_dialog(DialogAnswer::Cancel, window, cx)
                    }),
                )
                .child(card.child(row))
                .into_any_element(),
        )
    }

    fn render_status(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::global(cx).colors;
        let height = self.config.ui.status_height;
        let padding = self.config.styles.status.padding.unwrap_or(14.0);
        let background =
            crate::theme::color(&self.config.styles.status.background, colors.background);
        let border = crate::theme::color(&self.config.styles.status.border, colors.border);
        let mut left: Vec<AnyElement> = Vec::new();
        for id in self.config.status.left.clone() {
            if let Some(module) = module::status_module(&self.modules, &id) {
                if let Some(item) = module.status_item(&id, window, self, cx) {
                    left.push(item);
                }
            }
        }
        let mut right: Vec<AnyElement> = Vec::new();
        for id in self.config.status.right.clone() {
            if let Some(module) = module::status_module(&self.modules, &id) {
                if let Some(item) = module.status_item(&id, window, self, cx) {
                    right.push(item);
                }
            }
        }

        div()
            .h(px(height))
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px(px(padding))
            .bg(background)
            .debug_selector(|| "status-bar".to_owned())
            .when(self.config.layout.status_position == "top", |bar| {
                bar.border_b_1().border_color(border)
            })
            .when(self.config.layout.status_position != "top", |bar| {
                bar.border_t_1().border_color(border)
            })
            .text_size(px(self.config.ui.small()))
            .text_color(colors.muted_foreground)
            // The two groups are separate flex items so a long note name can
            // only ever consume the left group's own width: the left group
            // shrinks (`min_w_0`, `flex_shrink`) and truncates inside, while
            // the right group keeps its intrinsic size and stays on screen.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_w_0()
                    .flex_shrink(1.0)
                    .overflow_hidden()
                    .children(left),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .flex_none()
                    // The narrow-window test asserts this group is drawn inside
                    // the viewport; see `tests/ui_smoke.rs`.
                    .debug_selector(|| "status-right".to_owned())
                    .children(right),
            )
    }
}

impl Render for MdPad {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(path) = self.pending_open_note.take() {
            self.open_note(path, window, cx);
        }
        if self.textarea_stale && !self.uses_live_editor() {
            self.textarea_stale = false;
            self.syncing_textarea = true;
            self.suppress_typing_undo = true;
            let content = self.content.clone();
            let sel = self.live_editor.read(cx).selected_range();
            let clamped = sel.start.min(content.len())..sel.end.min(content.len());
            self.editor.update(cx, |state, cx| {
                state.set_value(content, window, cx);
                state.set_selected_range(clamped, cx);
            });
            self.suppress_typing_undo = false;
            self.syncing_textarea = false;
        }
        if self.mode != ViewMode::Edit {
            if let Some((ratio, retries)) = self.pending_preview_scroll_ratio.take() {
                let handle = self.preview_scroll.clone();
                let entity = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    let max_y = handle.max_offset().y.as_f32().abs();
                    if max_y > 1.0 {
                        handle.set_offset(point(px(0.), px(-(ratio * max_y))));
                        let _ = entity.update(cx, |_, cx| cx.notify());
                    } else if retries > 0 {
                        let _ = entity.update(cx, |this, cx| {
                            this.pending_preview_scroll_ratio = Some((ratio, retries - 1));
                            cx.notify();
                        });
                    }
                });
            }
        }
        if self.mode != ViewMode::Preview {
            if let Some((ratio, retries)) = self.pending_editor_scroll_ratio.take() {
                let slot = self.editor_scrollbar.clone();
                let entity = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    use gpui_kit::base::ScrollbarHandle as _;
                    let applied = if let Some(ctx) = slot.borrow().clone() {
                        let max_y = (ctx.content_size().height - ctx.viewport_bounds().size.height)
                            .as_f32();
                        if max_y > 1.0 {
                            ctx.set_offset(point(px(0.), px(-(ratio * max_y))));
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if applied {
                        let _ = entity.update(cx, |_, cx| cx.notify());
                    } else if retries > 0 {
                        let _ = entity.update(cx, |this, cx| {
                            this.pending_editor_scroll_ratio = Some((ratio, retries - 1));
                            cx.notify();
                        });
                    }
                });
            }
        }
        if self.focus_pending {
            self.focus_pending = false;
            let editor_handle = self.editor.read(cx).presentation().focus_handle().clone();
            let live_handle = self.live_editor.read(cx).focus_handle(cx);
            let handle = if self.mode == ViewMode::Preview {
                self.focus.clone()
            } else if self.uses_live_editor() {
                live_handle.clone()
            } else {
                editor_handle.clone()
            };
            // Do not steal focus from an inline input (rename) or any other
            // widget that took it during the click.
            let focused = window.focused(cx);
            let ours = focused
                .as_ref()
                .map(|current| {
                    current == &handle
                        || current == &self.focus
                        || current == &editor_handle
                        || current == &live_handle
                })
                .unwrap_or(true);
            if self.rename.is_none() && ours {
                window.defer(cx, move |window, cx| {
                    handle.focus(window, cx);
                });
            }
        }
        if !self.window_app_id_set {
            self.window_app_id_set = true;
            window.set_app_id("tuff");
        }
        let title = format!("tuff — {}", self.name);
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        if self.conflict && !self.conflict_asked && self.dialog.is_none() {
            self.open_conflict_dialog(cx);
        }
        if !self.startup_focus {
            self.startup_focus = true;
            let handle = if self.mode == ViewMode::Preview {
                self.focus.clone()
            } else {
                self.active_editor_focus_handle(cx)
            };
            window.defer(cx, move |window, cx| {
                handle.focus(window, cx);
            });
        }
        if !self.watch_started {
            self.watch_started = true;
            let this = cx.entity().downgrade();
            cx.spawn(async move |_, cx| loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |this, cx| {
                        this.check_config(cx);
                        this.tick_autosave(cx);
                    })
                    .is_err()
                {
                    break;
                }
            })
            .detach();
        }

        let colors = Theme::global(cx).colors;
        let ui = self.config.ui.clone();
        let sidebar = self.sidebar_open;
        let layout = self.config.layout.clone();
        let sidebar_visual = if sidebar {
            self.sidebar_drag_width.unwrap_or(layout.sidebar_width)
        } else {
            0.
        };
        let sidebar_width = sidebar_visual;
        // The resizer is a real 6 px strip between the panel and the work
        // area, so the editor may only have what is left after it — without
        // the subtraction the editor is laid out 6 px wider than its slot and
        // its right edge lands under the window border.
        let chrome = sidebar_width + RESIZER_WIDTH;
        let viewport_available = (window.viewport_size().width.as_f32() - chrome).max(0.);
        let explicit = if self.reload.has_custom_layout() {
            crate::layout_spec::slot_width(self.reload.layout(), "workspace")
        } else {
            None
        };
        // No synthetic floor here: `max(160)` used to hand the editor 160 px
        // even when the measured slot (a HUD workspace between two fixed rails
        // at a 720 px window) had almost none, and the content then painted
        // outside its slot. Whatever is left is the truth; the narrow-window
        // behaviour is the caller's problem, not an invented width.
        let available = explicit
            .or(self.measured_workspace)
            .map(|width| (width - chrome).max(0.0))
            .unwrap_or(viewport_available);
        let (editor_width, preview_width) = match self.mode {
            ViewMode::Preview => (0.0, available),
            ViewMode::Edit => (available, 0.0),
            ViewMode::Split => {
                let ratio = layout.split_ratio.clamp(0.2, 0.8);
                // The 1 px divider between the panes belongs to neither of
                // them; neither pane may become negative when the workspace
                // is narrower than the editor's 120 px floor.
                let inner = (available - 1.).max(0.0);
                let editor = ((inner * ratio).max(120.)).min(inner);
                (editor, inner - editor)
            }
        };

        let modules = self.modules.clone();
        // Slots are still given explicit widths: TextView does not wrap
        // correctly inside a flex container, so width-agnostic slots need a
        // different mechanism (measured widths) before dashboards can split.
        let flex_widths = (Some(editor_width), Some(preview_width));
        // The formatting bar stays visible in every mode, including read.
        let mut toolbar = module::slot_module(&modules, &self.config, Slot::Toolbar)
            .and_then(|module| module.render(Slot::Toolbar, None, window, self, cx));
        let editor = if self.mode.shows_editor() {
            module::slot_module(&modules, &self.config, Slot::Editor)
                .and_then(|module| module.render(Slot::Editor, flex_widths.0, window, self, cx))
        } else {
            None
        };
        let preview = if self.mode.shows_preview() {
            module::slot_module(&modules, &self.config, Slot::Preview)
                .and_then(|module| module.render(Slot::Preview, flex_widths.1, window, self, cx))
        } else {
            None
        };
        let sidebar_background =
            crate::theme::color(&self.config.styles.sidebar.background, colors.background);
        let sidebar = if self.sidebar_open {
            module::slot_module(&modules, &self.config, Slot::Sidebar)
                .and_then(|module| {
                    module.render(Slot::Sidebar, Some(layout.sidebar_width), window, self, cx)
                })
                .map(|element| {
                    // Content keeps the width from the start of the drag; the
                    // visible panel is clipped to the dragged edge. The border
                    // lives on the clipping wrapper so both vertical lines stay
                    // glued to the sidebar edge during the drag.
                    let mut wrapper = div()
                        .w(px(sidebar_visual))
                        .flex_none()
                        .debug_selector(|| "sidebar-panel".to_owned())
                        .h_full()
                        .overflow_hidden()
                        .bg(sidebar_background);
                    wrapper = if layout.sidebar_side == "right" {
                        wrapper.border_l_1().border_color(colors.border)
                    } else {
                        wrapper.border_r_1().border_color(colors.border)
                    };
                    wrapper.child(element).into_any_element()
                })
        } else {
            None
        };

        let resizer = div()
            .id("sidebar-resizer")
            .w(px(RESIZER_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .justify_center()
            .cursor(CursorStyle::ResizeLeftRight)
            .debug_selector(|| "resizer-strip".to_owned())
            .hover(|style| style.bg(colors.accent))
            .on_drag(SidebarDrag, |_, _, _, cx| cx.new(|_| SidebarDrag))
            .child(div().w(px(1.)).h_full().bg(colors.border));

        let side_right = layout.sidebar_side == "right";
        let mut content = div().flex().h_full().min_h_0();
        if let Some(editor) = editor {
            content = content.child(editor);
        }
        match self.mode {
            ViewMode::Split => {
                content = content.child(div().w(px(1.)).h_full().bg(colors.border));
                if let Some(preview) = preview {
                    content = content.child(preview);
                }
            }
            ViewMode::Preview => {
                if let Some(preview) = preview {
                    content = content.child(preview);
                }
            }
            ViewMode::Edit => {}
        }

        let mut header_row: Option<AnyElement> = None;
        if layout.toolbar_in_editor {
            let header = if self.sidebar_open {
                module::slot_module(&modules, &self.config, Slot::Sidebar)
                    .and_then(|module| module.render_header(Some(sidebar_visual), window, self, cx))
            } else {
                None
            };
            let bar = toolbar.take();
            if header.is_some() || bar.is_some() {
                let mut row = div()
                    .flex()
                    .w_full()
                    .flex_none()
                    .h(px(ui.toolbar_height))
                    .min_h_0()
                    .debug_selector(|| "header-row".to_owned());
                let bar = bar.map(|bar| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(bar)
                        .into_any_element()
                });
                let bar = bar.unwrap_or_else(|| div().flex_1().into_any_element());
                let divider = div()
                    .w(px(RESIZER_WIDTH))
                    .h_full()
                    .flex_none()
                    .flex()
                    .justify_center()
                    .border_b_1()
                    .border_color(colors.border)
                    .debug_selector(|| "header-divider".to_owned())
                    .child(div().w(px(1.)).h_full().bg(colors.border))
                    .into_any_element();
                match (side_right, header) {
                    (false, Some(header)) => {
                        row = row.child(header).child(divider).child(bar);
                    }
                    (true, Some(header)) => {
                        row = row.child(bar).child(divider).child(header);
                    }
                    (_, None) => {
                        row = row.child(bar);
                    }
                }
                header_row = Some(row.into_any_element());
            }
        }

        let measured = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, cx| {
                let width = bounds.size.width.as_f32();
                let Some(this) = measured.upgrade() else {
                    return;
                };
                let changed = this.update(cx, |this, cx| {
                    if (this.measured_workspace.unwrap_or(0.0) - width).abs() > 0.5 {
                        this.measured_workspace = Some(width);
                        cx.notify();
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    // `notify` inside prepaint does not schedule a frame in
                    // GPUI: the draw is already running and the window is not
                    // marked dirty, so the layout would keep the previous
                    // measurement until some unrelated redraw (mouse move,
                    // autosave tick, cursor blink). After a window resize that
                    // is the difference between the content re-centring at once
                    // and only after a visible stall. Ask for the frame
                    // explicitly; the callback runs with the draw finished, so
                    // `notify` there schedules a real one.
                    let this = measured.clone();
                    window.on_next_frame(move |_, cx| {
                        if let Some(this) = this.upgrade() {
                            this.update(cx, |_, cx| cx.notify());
                        }
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let mut main_row = div().flex_1().min_h_0().flex().child(measure);
        if side_right {
            main_row = main_row.child(content);
            main_row = main_row.child(resizer);
            if let Some(sidebar) = sidebar {
                main_row = main_row.child(sidebar);
            }
        } else {
            if let Some(sidebar) = sidebar {
                main_row = main_row.child(sidebar);
            }
            main_row = main_row.child(resizer);
            main_row = main_row.child(content);
        }
        // The narrow-window test measures this element to prove the editor
        // never paints outside its workspace slot (VIS-08).
        let mut body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .debug_selector(|| "workspace".to_owned());
        if let Some(header_row) = header_row {
            body = body.child(header_row);
        }
        body = body.child(main_row);
        let mut parts = crate::layout_spec::Parts {
            toolbar,
            workspace: Some(body.into_any_element()),
            status: Some(self.render_status(window, cx).into_any_element()),
        };
        let viewport = window.viewport_size();
        let content = crate::layout_spec::render_root(
            self.reload.layout(),
            &mut parts,
            &colors,
            &ui,
            (viewport.width.as_f32(), viewport.height.as_f32()),
        );
        let content: AnyElement =
            if crate::layout_spec::transition_animates(self.config.ui.transition_ms) {
                let transition_ms = self.config.ui.transition_ms.clamp(0.0, 1200.0);
                let animation = Animation::new(Duration::from_millis(transition_ms as u64))
                    .with_easing(ease_out_quint());
                div()
                    .size_full()
                    .child(content)
                    .with_animation(
                        format!("view-transition-{}", self.transition),
                        animation,
                        move |element, value| element.opacity(value.clamp(0.0, 1.0)),
                    )
                    .into_any_element()
            } else {
                content
            };

        let quick_open = self.render_quick_open(cx);
        let vault_search = self.render_vault_search(cx);
        let find = self.render_find(cx);
        let preview_vim_cmd = (self.mode == ViewMode::Preview)
            .then(|| self.vim_command_line())
            .flatten()
            .map(|line| {
                let zero_label = self.lang().t("0 совп.", "0 matches");
                let count = self.vim_search_count().map(|(cur, total)| {
                    if total == 0 {
                        zero_label.to_owned()
                    } else {
                        format!("{}/{}", cur + 1, total)
                    }
                });
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .px(px(8.))
                    .py(px(3.))
                    .bg(colors.background)
                    .border_t_1()
                    .border_color(colors.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .font_family(self.config.ui.mono_font_family.clone())
                    .text_size(px(self.config.ui.mono_font_size))
                    .text_color(colors.foreground)
                    .child(line)
                    .when_some(count, |row, label| {
                        row.child(div().text_color(colors.muted_foreground).child(label))
                    })
                    .into_any_element()
            });
        let dialog = self.render_dialog(cx);
        div()
            .id("mdpad-root")
            .key_context("mdpad")
            .track_focus(&self.focus)
            .child(TextSelectionLayer)
            .w(px(viewport.width.as_f32()))
            .h(px(viewport.height.as_f32()))
            .flex()
            .flex_col()
            .bg(colors.background)
            .text_color(colors.foreground)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // A question takes every key: nothing typed at the modal may
                // reach the document, the Vim layer or a keybinding behind it.
                if this.dialog.is_some() {
                    this.handle_dialog_key(event, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if this.quick_open.is_some() {
                    if this.handle_quick_open_key(event, window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    return;
                }
                if this.vault_search.is_some() {
                    if this.handle_vault_search_key(event, window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    return;
                }
                if this.find.is_some() {
                    if this.handle_find_key(event, window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    return;
                }
                if !this.config.editor.vim && !this.sidebar_focus && this.rename.is_none() {
                    let mods = event.keystroke.modifiers;
                    let key = event.keystroke.key.as_str();
                    if mods.control && !mods.alt && !mods.platform {
                        if key == "z" && !mods.shift {
                            this.undo_non_vim(window, cx);
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                        if (key == "z" && mods.shift) || (key == "y" && !mods.shift) {
                            this.redo_non_vim(window, cx);
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                    }
                }
                if this.config.editor.vim
                    && this.mode == ViewMode::Preview
                    && !this.sidebar_focus
                    && this.rename.is_none()
                    && this.handle_vim_preview_key(event, window, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if this.handle_pane_key(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                // The modal owns the pointer while it is up; it restores the
                // editor focus itself when it closes.
                if this.dialog.is_some()
                    || this.quick_open.is_some()
                    || this.vault_search.is_some()
                    || this.find.is_some()
                {
                    return;
                }
                // In read mode the preview text view must receive the mouse
                // down itself, otherwise selection and copy never start.
                if this.mode == ViewMode::Preview {
                    if window.focused(cx).is_none() {
                        this.focus.focus(window, cx);
                    }
                    return;
                }
                // Clicking non-focusable chrome (sidebar rows, toolbar, status
                // bar) must not leave the window without a focused element.
                let editor = this.active_editor_focus_handle(cx);
                let focused = window.focused(cx);
                let ours = focused
                    .as_ref()
                    .map(|handle| handle == &editor || handle == &this.focus)
                    .unwrap_or(true);
                if ours {
                    this.request_editor_focus(cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.commit_sidebar_width(cx)),
            )
            .text_size(px(ui.regular()))
            .font_family(ui.font_family.clone())
            .on_action(cx.listener(|this, _: &Save, window, cx| {
                let _ = this.save(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SaveAs, window, cx| {
                let _ = this.save(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenFile, window, cx| this.open(window, cx)))
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| this.open_folder(window, cx)))
            .on_action(
                cx.listener(|this, _: &Bold, window, cx| {
                    this.format(FormatAction::Bold, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &Italic, window, cx| {
                this.format(FormatAction::Italic, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &Link, window, cx| {
                    this.format(FormatAction::Link, window, cx)
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if let Some(action) = this.parsed_keymap.action_for(&event.keystroke) {
                    this.dispatch_key_action(action, window, cx);
                    this.pending_space = false;
                    cx.stop_propagation();
                }
            }))
            .on_drag_move::<SidebarDrag>(cx.listener(
                |this, event: &DragMoveEvent<SidebarDrag>, window, cx| {
                    let x = event.event.position.x.as_f32();
                    let viewport = window.viewport_size().width.as_f32();
                    let width = if this.config().layout.sidebar_side == "right" {
                        viewport - x
                    } else {
                        x
                    };
                    this.preview_sidebar_width(width, cx);
                },
            ))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(
                cx.listener(|this, _: &ToggleLivePreview, _, cx| this.toggle_live_preview(cx)),
            )
            .on_action(cx.listener(|this, _: &FocusSidebar, _, cx| this.focus_sidebar(cx)))
            .on_action(
                cx.listener(|this, _: &FocusEditor, window, cx| this.focus_editor(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ModeEdit, window, cx| {
                this.set_mode(ViewMode::Edit, cx);
                this.focus_editor(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModeSplit, window, cx| {
                this.set_mode(ViewMode::Split, cx);
                this.focus_editor(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModePreview, window, cx| {
                this.set_mode(ViewMode::Preview, cx);
                this.focus.focus(window, cx);
            }))
            .child(content)
            .children(preview_vim_cmd)
            .children(find)
            .children(quick_open)
            .children(vault_search)
            .children(dialog)
    }
}

#[derive(Clone)]
struct SidebarDrag;

impl Render for SidebarDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(0.)).h(px(0.))
    }
}

/// A non-existing sibling name for a duplicate: `name copy`, `name copy 2`, ...
fn unique_copy_path(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    unique_copy_path_in(path, parent)
}

fn unique_copy_path_in(path: &Path, parent: &Path) -> PathBuf {
    let is_dir = path.is_dir();
    let stem = if is_dir {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "copy".to_owned())
    } else {
        path.file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "copy".to_owned())
    };
    let extension = if is_dir {
        None
    } else {
        path.extension().map(|extension| extension.to_owned())
    };
    for index in 0..1000 {
        let suffix = if index == 0 {
            " copy".to_owned()
        } else {
            format!(" copy {}", index + 1)
        };
        let mut name = format!("{stem}{suffix}");
        if let Some(extension) = &extension {
            name.push('.');
            name.push_str(&extension.to_string_lossy());
        }
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem} copy"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyAction {
    Save,
    SaveAs,
    Open,
    OpenFolder,
    Bold,
    Italic,
    Link,
    ToggleSidebar,
    ToggleLivePreview,
    QuickOpen,
    Find,
    SearchVault,
    ModeEdit,
    ModeSplit,
    ModePreview,
}

struct ParsedKeyMap {
    save: Option<Keystroke>,
    save_as: Option<Keystroke>,
    open: Option<Keystroke>,
    open_folder: Option<Keystroke>,
    bold: Option<Keystroke>,
    italic: Option<Keystroke>,
    link: Option<Keystroke>,
    toggle_sidebar: Option<Keystroke>,
    toggle_live_preview: Option<Keystroke>,
    quick_open: Option<Keystroke>,
    find: Option<Keystroke>,
    search_vault: Option<Keystroke>,
    mode_edit: Option<Keystroke>,
    mode_split: Option<Keystroke>,
    mode_preview: Option<Keystroke>,
}

impl ParsedKeyMap {
    fn from_config(config: &Config, os: OperatingSystem) -> Self {
        let parse = |raw: &str| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Keystroke::parse_with_os(trimmed, os).ok()
            }
        };
        Self {
            save: parse(&config.keymap.save),
            save_as: parse(&config.keymap.save_as),
            open: parse(&config.keymap.open),
            open_folder: parse(&config.keymap.open_folder),
            bold: parse(&config.keymap.bold),
            italic: parse(&config.keymap.italic),
            link: parse(&config.keymap.link),
            toggle_sidebar: parse(&config.keymap.toggle_sidebar),
            toggle_live_preview: parse(&config.keymap.toggle_live_preview),
            quick_open: parse(&config.keymap.quick_open),
            find: parse(&config.keymap.find),
            search_vault: parse(&config.keymap.search_vault),
            mode_edit: parse(&config.keymap.mode_edit),
            mode_split: parse(&config.keymap.mode_split),
            mode_preview: parse(&config.keymap.mode_preview),
        }
    }

    fn matches(binding: &Option<Keystroke>, keystroke: &Keystroke) -> bool {
        binding
            .as_ref()
            .is_some_and(|key| key.key == keystroke.key && key.modifiers == keystroke.modifiers)
    }

    fn action_for(&self, keystroke: &Keystroke) -> Option<KeyAction> {
        let table = [
            (&self.save_as, KeyAction::SaveAs),
            (&self.save, KeyAction::Save),
            (&self.open, KeyAction::Open),
            (&self.open_folder, KeyAction::OpenFolder),
            (&self.bold, KeyAction::Bold),
            (&self.italic, KeyAction::Italic),
            (&self.link, KeyAction::Link),
            (&self.toggle_live_preview, KeyAction::ToggleLivePreview),
            (&self.toggle_sidebar, KeyAction::ToggleSidebar),
            (&self.quick_open, KeyAction::QuickOpen),
            (&self.search_vault, KeyAction::SearchVault),
            (&self.find, KeyAction::Find),
            (&self.mode_edit, KeyAction::ModeEdit),
            (&self.mode_split, KeyAction::ModeSplit),
            (&self.mode_preview, KeyAction::ModePreview),
        ];
        table
            .into_iter()
            .find(|(binding, _)| Self::matches(binding, keystroke))
            .map(|(_, action)| action)
    }
}

impl MdPad {
    fn dispatch_key_action(
        &mut self,
        action: KeyAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            KeyAction::Save => {
                let _ = self.save(false, window, cx);
            }
            KeyAction::SaveAs => {
                let _ = self.save(true, window, cx);
            }
            KeyAction::Open => self.open(window, cx),
            KeyAction::OpenFolder => self.open_folder(window, cx),
            KeyAction::Bold => self.format(FormatAction::Bold, window, cx),
            KeyAction::Italic => self.format(FormatAction::Italic, window, cx),
            KeyAction::Link => self.format(FormatAction::Link, window, cx),
            KeyAction::ToggleSidebar => self.toggle_sidebar(cx),
            KeyAction::ToggleLivePreview => self.toggle_live_preview(cx),
            KeyAction::QuickOpen => self.open_quick_open(window, cx),
            KeyAction::Find => self.open_find(window, cx),
            KeyAction::SearchVault => self.open_vault_search(window, cx),
            KeyAction::ModeEdit => {
                self.set_mode(ViewMode::Edit, cx);
                self.focus_editor(window, cx);
            }
            KeyAction::ModeSplit => {
                self.set_mode(ViewMode::Split, cx);
                self.focus_editor(window, cx);
            }
            KeyAction::ModePreview => {
                self.set_mode(ViewMode::Preview, cx);
                self.focus.focus(window, cx);
            }
        }
    }
}

fn bind_user_keys(cx: &mut App) {
    // `parse` rejects whitespace between identifiers — contexts nest with `>`.
    // A failed parse becomes `None` here, and a binding without a predicate is
    // global: it outranks the focused field's own bindings in every context
    // (that is how a `"vim-normal Input"` typo killed Backspace in plain
    // editing). Keep the `>`.
    let editor_context = KeyBindingContextPredicate::parse("vim-normal")
        .ok()
        .map(Rc::new);
    let editor_inner_context = KeyBindingContextPredicate::parse("vim-normal > Input")
        .ok()
        .map(Rc::new);
    let mut bindings: Vec<KeyBinding> = Vec::new();

    if let Ok(binding) = KeyBinding::load(
        "shift-v",
        Box::new(VimVisualLine),
        editor_context.clone(),
        false,
        None,
        cx,
    ) {
        bindings.push(binding);
    }

    if let Ok(binding) = KeyBinding::load(
        "ctrl-v",
        Box::new(VimBlockVisual),
        editor_inner_context.clone(),
        false,
        None,
        cx,
    ) {
        bindings.push(binding);
    }

    // The text field binds `backspace` in its own `Input` context and deletes a
    // character whatever the read-only flag says. Under Vim's block cursor the
    // key belongs to the Vim layer instead (`R` restores what it replaced), so
    // bind it deeper down — `vim-normal > Input` — which outranks the field.
    // Vim's Insert mode keeps the plain context and the field's own binding.
    for keys in ["backspace", "shift-backspace"] {
        if let Ok(binding) = KeyBinding::load(
            keys,
            Box::new(VimBackspace),
            editor_inner_context.clone(),
            false,
            None,
            cx,
        ) {
            bindings.push(binding);
        }
    }

    let insert_context = KeyBindingContextPredicate::parse("vim-insert")
        .ok()
        .map(Rc::new);
    for keys in ["ctrl-v", "ctrl-shift-v"] {
        if let Ok(binding) = KeyBinding::load(
            keys,
            Box::new(VimPaste),
            insert_context.clone(),
            false,
            None,
            cx,
        ) {
            bindings.push(binding);
        }
    }

    // Sidebar/editor focus keys are not Vim keys: they work in plain editing
    // too, so they stay global (the text field does not use `ctrl-h`/`ctrl-l`).
    if let Ok(binding) = KeyBinding::load("ctrl-h", Box::new(FocusSidebar), None, false, None, cx) {
        bindings.push(binding);
    }
    if let Ok(binding) = KeyBinding::load("ctrl-l", Box::new(FocusEditor), None, false, None, cx) {
        bindings.push(binding);
    }

    cx.bind_keys(bindings);
}

pub(crate) fn inserted_text(base: &str, current: &str) -> String {
    let base_bytes = base.as_bytes();
    let current_bytes = current.as_bytes();
    let mut start = 0;
    while start < base_bytes.len().min(current_bytes.len())
        && base_bytes[start] == current_bytes[start]
    {
        start += 1;
    }
    while start > 0 && !current.is_char_boundary(start) {
        start -= 1;
    }
    let mut base_end = base_bytes.len();
    let mut current_end = current_bytes.len();
    while base_end > start
        && current_end > start
        && base_bytes[base_end - 1] == current_bytes[current_end - 1]
    {
        base_end -= 1;
        current_end -= 1;
    }
    while current_end < current.len() && !current.is_char_boundary(current_end) {
        current_end += 1;
    }
    current.get(start..current_end).unwrap_or("").to_owned()
}

pub(crate) fn invert_find_cmd(command: char) -> char {
    match command {
        'f' => 'F',
        'F' => 'f',
        't' => 'T',
        'T' => 't',
        other => other,
    }
}

pub(crate) fn split_substitute_args(input: &str) -> Option<(String, String, String)> {
    let mut parts: Vec<String> = Vec::with_capacity(3);
    let mut current = String::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(&next) = chars.peek() {
                if next == '/' || next == '\\' {
                    current.push(next);
                    chars.next();
                    continue;
                }
            }
            current.push(ch);
        } else if ch == '/' && parts.len() < 2 {
            parts.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    parts.push(current);
    if parts.len() >= 2 {
        let pattern = parts[0].clone();
        let replacement = parts[1].clone();
        let flags = parts.get(2).cloned().unwrap_or_default();
        Some((pattern, replacement, flags))
    } else {
        None
    }
}

pub fn find_exact_ranges(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut offset = 0usize;
    while let Some(pos) = haystack[offset..].find(needle) {
        let start = offset + pos;
        let end = start + needle.len();
        out.push((start, end));
        offset = end;
    }
    out
}

pub fn find_case_insensitive_ranges(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    let needle_lower: Vec<char> = needle.to_lowercase().chars().collect();
    if needle_lower.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut next_allowed = 0usize;
    for (start, _) in haystack.char_indices() {
        if start < next_allowed {
            continue;
        }
        let mut h_chars = haystack[start..].char_indices();
        let mut matched_end = None;
        let mut ok = true;
        for &nc in &needle_lower {
            let Some((rel_idx, hc)) = h_chars.next() else {
                ok = false;
                break;
            };
            let mut hc_lower = hc.to_lowercase();
            if hc_lower.next() != Some(nc) || hc_lower.next().is_some() {
                ok = false;
                break;
            }
            matched_end = Some(start + rel_idx + hc.len_utf8());
        }
        if ok {
            if let Some(end) = matched_end {
                out.push((start, end));
                next_allowed = end;
            }
        }
    }
    out
}

fn collect_vault_files(
    nodes: &[crate::vault::Node],
    root: &Path,
    out: &mut Vec<(String, String, PathBuf)>,
) {
    for node in nodes {
        if node.is_dir {
            collect_vault_files(&node.children, root, out);
        } else {
            let rel = node
                .path
                .strip_prefix(root)
                .unwrap_or(&node.path)
                .to_string_lossy()
                .into_owned();
            out.push((node.name.clone(), rel, node.path.clone()));
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "untitled.md".to_owned())
}

#[cfg(test)]
mod sidebar_fs_tests {
    use super::unique_copy_path;
    use std::fs;

    #[test]
    fn duplicate_names_avoid_collisions() {
        let root = std::env::temp_dir().join(format!("mdpad-copy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let note = root.join("note.md");
        fs::write(&note, "a").unwrap();
        let first = unique_copy_path(&note);
        assert_eq!(first.file_name().unwrap(), "note copy.md");
        fs::write(&first, "b").unwrap();
        let second = unique_copy_path(&note);
        assert_eq!(second.file_name().unwrap(), "note copy 2.md");
        let _ = fs::remove_dir_all(&root);
    }
}
