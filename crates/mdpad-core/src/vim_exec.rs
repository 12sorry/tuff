use std::path::PathBuf;

use gpui_kit::component::input::{MoveDown, MoveUp};
use gpui_kit::*;

use crate::app::{inserted_text, invert_find_cmd, split_substitute_args, MdPad, MotionKind};
use crate::vim::{
    big_word_end as vim_big_word_end, big_word_end_prev as vim_big_word_end_prev,
    big_word_next as vim_big_word_next, big_word_prev as vim_big_word_prev,
    bracket_object_count as vim_bracket_object_count, char_next as vim_char_next,
    char_prev as vim_char_prev, find_char as vim_find_char, find_match as vim_find_match,
    first_non_blank as vim_first_non_blank, langmap as vim_langmap, line_bounds as vim_line_bounds,
    line_chars as vim_line_chars, line_offset as vim_line_offset,
    matching_bracket as vim_matching_bracket, non_blank_at as vim_non_blank_at,
    offset_at_column as vim_offset_at_column, offset_at_row_col as vim_offset_at_row_col,
    paragraph_next as vim_paragraph_next, paragraph_object as vim_paragraph_object,
    paragraph_prev as vim_paragraph_prev, quote_object as vim_quote_object, row_col as vim_row_col,
    row_count as vim_row_count, sentence_end as vim_sentence_end,
    sentence_next as vim_sentence_next, sentence_prev as vim_sentence_prev,
    sentence_start as vim_sentence_start, shift_key as vim_shift_key, tag_object as vim_tag_object,
    word_char_at as vim_word_char_at, word_end as vim_word_end, word_end_prev as vim_word_end_prev,
    word_next as vim_word_next, word_object_class as vim_word_object, word_prev as vim_word_prev,
};
use crate::vim_state::{VimMode, VimRepeat, VimSnapshot};

impl MdPad {
    pub fn vim_enabled(&self) -> bool {
        self.config.editor.vim
    }

    pub fn vim_mode(&self) -> VimMode {
        self.vim.mode()
    }

    pub fn vim_pending(&self) -> Option<char> {
        self.vim.pending()
    }

    /// Live `(anchor, head)` for charwise visual mode.
    ///
    /// Arrow keys and mouse drags are handled by the text input itself and
    /// do not move the stored head, so deriving the pair from the selection
    /// keeps the block caret and `y`/`d` behaviour in sync anyway.
    fn vim_visual_pair(&self, cx: &App) -> (usize, usize) {
        let range = self.ed_selected_range(cx);
        if range.start == range.end {
            return (
                self.vim.visual().anchor().unwrap_or(range.start),
                range.start,
            );
        }
        let text = self.ed_value(cx);
        if self.ed_is_selection_reversed(cx) {
            (vim_char_prev(&text, range.end), range.start)
        } else {
            (range.start, vim_char_prev(&text, range.end))
        }
    }

    fn vim_visual_head(&self, cx: &App) -> usize {
        self.vim_visual_pair(cx).1
    }

    /// Adopt a selection the mouse made in Normal mode as a Vim visual
    /// selection, so the next operator acts on it. Returns `false` when the
    /// editor selection is empty (a plain click), leaving Vim untouched.
    fn vim_adopt_mouse_selection(&mut self, cx: &mut Context<Self>) -> bool {
        {
            let range = self.ed_selected_range(cx);
            if range.start == range.end {
                return false;
            }
        }
        let (anchor, head) = self.vim_visual_pair(cx);
        self.vim.set_visual_selection(anchor, head);
        self.vim.set_mode(VimMode::Visual);
        self.set_vim_visual(head, cx);
        true
    }

    /// Byte offset of the character the Vim caret should sit on.
    ///
    /// In visual modes the gpui selection end is one character to the
    /// right of the character under the cursor, so the editor paints the
    /// block caret from this offset instead.
    pub fn vim_caret_offset(&self, cx: &App) -> Option<usize> {
        if !self.config.editor.vim || self.vim.mode() == VimMode::Insert {
            return None;
        }
        match self.vim.mode() {
            VimMode::Visual => Some(self.vim_visual_head(cx)),
            VimMode::VisualLine => Some(self.vim.visual().line_target()),
            VimMode::VisualBlock => {
                let head = self.vim.visual().block_head()?;
                Some(vim_offset_at_row_col(&self.content, head.0, head.1))
            }
            _ => Some(self.vim_cursor(cx)),
        }
    }

    pub fn vim_mode_label(&self) -> &'static str {
        match self.vim.mode() {
            VimMode::Normal => "NORMAL",
            VimMode::Insert => "INSERT",
            VimMode::Replace => "REPLACE",
            VimMode::Visual => "VISUAL",
            VimMode::VisualLine => "VISUAL LINE",
            VimMode::VisualBlock => "VISUAL BLOCK",
            VimMode::Command => "COMMAND",
        }
    }

    pub fn vim_command_line(&self) -> Option<String> {
        if self.vim.mode() == VimMode::Command {
            Some(self.vim.command().prompt())
        } else {
            None
        }
    }

    pub fn set_vim(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let was_live = self.uses_live_editor();
        self.config.editor.vim = enabled;
        self.user.editor.vim = enabled;
        self.vim.set_mode(if enabled {
            VimMode::Normal
        } else {
            VimMode::Insert
        });
        self.vim.cancel_pending();
        self.vim.clear_visual_anchor();
        self.vim.clear_command();
        self.vim_sync_readonly(cx);
        let now_live = self.uses_live_editor();
        if was_live != now_live {
            if now_live {
                let sel = self.ed_selected_range(cx);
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

    /// Turn a raw GPUI keystroke into the Vim key name.
    ///
    /// The Cyrillic letter is mapped to the key on the same physical US
    /// position, and only then is Shift applied: a Cyrillic capital arrives
    /// as a single multi-byte character, so a byte-length check would skip
    /// the shift entirely. When the last letter was Cyrillic the layout is
    /// treated as Russian, which lets the physical `/` key produce `.`/`,`
    /// and still reach `/` and `?`.
    pub(crate) fn vim_normalize(&mut self, event: &KeyDownEvent) -> String {
        let raw = event.keystroke.key.as_str();
        let key_char = event.keystroke.key_char.as_deref();
        let mut cyrillic = false;
        if let Some(ch) = key_char.and_then(|value| value.chars().next()) {
            if ch.is_alphabetic() {
                cyrillic = !ch.is_ascii();
                self.vim.set_ru_layout(cyrillic);
            }
        }
        let source = if cyrillic {
            key_char.unwrap_or(raw)
        } else {
            raw
        };
        let mut normalized = if cyrillic {
            vim_langmap(source)
        } else if self.vim.ru_layout() {
            match source {
                "." => "/".to_owned(),
                "," => "?".to_owned(),
                other => vim_langmap(other),
            }
        } else {
            vim_langmap(source)
        };
        if event.keystroke.modifiers.shift {
            normalized = vim_shift_key(&normalized);
        }
        normalized
    }

    /// Normalize a Ctrl/Cmd shortcut key across Latin and Russian layouts.
    fn vim_ctrl_key(event: &KeyDownEvent) -> String {
        let raw = event.keystroke.key.as_str();
        let mapped = if raw.chars().count() == 1 {
            vim_langmap(raw)
        } else if let Some(ch) = event
            .keystroke
            .key_char
            .as_deref()
            .and_then(|value| value.chars().next())
            .filter(|ch| ch.is_alphabetic() && !ch.is_ascii())
        {
            vim_langmap(&ch.to_string())
        } else {
            raw.to_owned()
        };
        mapped.to_ascii_lowercase()
    }

    fn write_system_clipboard(&mut self, text: String, cx: &App) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.clone()));
        self.last_clipboard_sync = Some(text);
    }

    fn vim_read_paste_register(&mut self, target: Option<char>, cx: &App) -> crate::vim::Register {
        let read_os = || cx.read_from_clipboard().and_then(|item| item.text());
        if matches!(target, Some('+') | Some('*')) {
            return if let Some(text) = read_os() {
                self.last_clipboard_sync = Some(text.clone());
                crate::vim::Register {
                    text,
                    linewise: false,
                    blockwise: false,
                }
            } else {
                crate::vim::Register::default()
            };
        }
        if target.is_some() {
            return self.vim.read_register(target).unwrap_or_default();
        }
        let local = self.vim.read_register(None).unwrap_or_default();
        if local.text.is_empty() {
            if let Some(text) = read_os().filter(|t| !t.is_empty()) {
                self.last_clipboard_sync = Some(text.clone());
                return crate::vim::Register {
                    text,
                    linewise: false,
                    blockwise: false,
                };
            }
            return local;
        }
        if self.last_clipboard_sync.is_some() {
            if let Some(ext) = read_os().filter(|t| !t.is_empty()) {
                if self.last_clipboard_sync.as_deref() != Some(ext.as_str()) {
                    self.last_clipboard_sync = Some(ext.clone());
                    return crate::vim::Register {
                        text: ext,
                        linewise: false,
                        blockwise: false,
                    };
                }
            }
        }
        local
    }

    /// Intercept Ctrl/Cmd+V image or file-path pastes in non-Vim `LiveEditor`.
    pub fn handle_live_image_paste(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = event.keystroke.modifiers;
        if !(mods.control || mods.platform) || mods.alt {
            return false;
        }
        if Self::vim_ctrl_key(event) != "v" {
            return false;
        }
        let Some(clipboard) = cx.read_from_clipboard() else {
            return false;
        };
        let has_media = clipboard.entries().iter().any(|entry| {
            matches!(
                entry,
                ClipboardEntry::Image(_) | ClipboardEntry::ExternalPaths(_)
            )
        });
        if !has_media {
            return false;
        }
        self.vim_paste_clipboard(window, cx);
        true
    }

    pub fn handle_vim_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.config.editor.vim {
            return false;
        }
        if self.uses_live_editor() && !self.live_editor.read(cx).has_been_focused() {
            self.live_editor.update(cx, |s, cx| s.mark_focused(cx));
        }
        let live = self.ed_value(cx);
        if live != self.content {
            self.content = live;
        }
        let modifiers = event.keystroke.modifiers;
        let mapped = self.vim_normalize(event);
        let literal = self.vim.mode() == VimMode::Insert || self.vim.mode() == VimMode::Command;
        let key = if literal {
            event.keystroke.key.as_str()
        } else {
            mapped.as_str()
        };
        if self.vim_recording.is_some() {
            let insertish = matches!(self.vim.mode(), VimMode::Insert | VimMode::Replace);
            if !insertish && key == "q" {
                if let Some((register, keys)) = self.vim_recording.take() {
                    self.vim_macros.insert(register, keys);
                    self.vim_last_macro = Some(register);
                    self.toast(format!("Макрос @{register} записан"));
                }
                return true;
            }
            if let Some((_, keys)) = &mut self.vim_recording {
                keys.push(event.keystroke.clone());
            }
        }
        if self.vim.mode() == VimMode::Insert {
            if self.vim.visual_block_insert().is_some() {
                if key == "escape" || (modifiers.control && key == "[") {
                    self.vim_block_finish_insert(cx);
                    return true;
                }
                if key == "backspace" {
                    self.vim_block_backspace(window, cx);
                    return true;
                }
                let input = if key == "enter" {
                    Some("\n".to_owned())
                } else if key == "tab" {
                    Some("\t".to_owned())
                } else if modifiers.control || modifiers.alt || modifiers.platform {
                    None
                } else {
                    event
                        .keystroke
                        .key_char
                        .clone()
                        .filter(|ch| !ch.is_empty())
                        .or_else(|| {
                            if key == "space" {
                                Some(" ".to_owned())
                            } else if key.chars().count() == 1 {
                                Some(key.to_owned())
                            } else {
                                None
                            }
                        })
                };
                if let Some(input) = input {
                    self.vim_block_type(&input, window, cx);
                }
                return true;
            }
            if (modifiers.control || modifiers.platform) && !modifiers.alt {
                let ctrl_key = Self::vim_ctrl_key(event);
                match ctrl_key.as_str() {
                    "v" => {
                        self.vim_paste_clipboard(window, cx);
                        return true;
                    }
                    "c" => {
                        let text = self.ed_selected_text(cx);
                        if !text.is_empty() {
                            self.write_system_clipboard(text, cx);
                            self.toast(self.lang().t("Скопировано", "Copied"));
                        }
                        return true;
                    }
                    "x" => {
                        let range = self.ed_selected_range(cx);
                        if range.start != range.end {
                            let text = self.ed_selected_text(cx);
                            self.write_system_clipboard(text, cx);
                            self.vim_push_undo(cx);
                            self.ed_replace_range(range, "", window, cx);
                            self.toast(self.lang().t("Вырезано", "Cut"));
                        }
                        return true;
                    }
                    _ => {}
                }
            }
            if key == "escape" || (modifiers.control && key == "[") {
                let current = self.ed_value(cx);
                let inserted = inserted_text(self.vim.insert_base(), &current);
                if let Some(change) = self.vim.take_change() {
                    if !inserted.is_empty() {
                        let repeat = if change.lines() {
                            VimRepeat::ChangeLines {
                                count: change.count(),
                                text: inserted,
                            }
                        } else {
                            VimRepeat::Change {
                                motion: change.motion().to_owned(),
                                count: change.count(),
                                text: inserted,
                            }
                        };
                        self.vim.record_repeat(repeat);
                    }
                } else if !inserted.is_empty() {
                    self.vim.record_repeat(VimRepeat::Insert {
                        kind: self.vim.insert_kind(),
                        text: inserted,
                    });
                }
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (start, _) = vim_line_bounds(&text, cursor);
                let target = if cursor > start {
                    vim_char_prev(&text, cursor)
                } else {
                    cursor
                };
                self.vim.set_mode(VimMode::Normal);
                self.vim.cancel_pending();
                self.set_vim_cursor(target, cx);
                return true;
            }
            return false;
        }
        if self.vim.mode() == VimMode::Replace {
            return self.handle_replace_key(event, window, cx);
        }
        if self.vim.mode() == VimMode::Command {
            return self.handle_command_key(event, window, cx);
        }
        if self.vim.register_prefix()
            && self.vim.mode() != VimMode::Insert
            && self.vim.mode() != VimMode::Command
        {
            self.vim.clear_register_prefix();
            if key.chars().count() == 1 {
                self.vim.set_register(key.chars().next());
            }
            cx.notify();
            return true;
        }
        if key == "[" && modifiers.control {
            self.vim.set_mode(VimMode::Normal);
            self.vim.cancel_pending();
            cx.notify();
            return true;
        }
        if (modifiers.control || modifiers.platform) && !modifiers.alt {
            let ctrl_key = Self::vim_ctrl_key(event);
            match ctrl_key.as_str() {
                "v" if modifiers.shift || modifiers.platform => {
                    self.vim_paste_clipboard(window, cx);
                    return true;
                }
                "v" if modifiers.control => {
                    self.vim_block_start(cx);
                    return true;
                }
                "c" => {
                    if self.vim.mode() == VimMode::VisualBlock {
                        let text = self.vim_block_text();
                        if !text.is_empty() {
                            self.write_system_clipboard(text.clone(), cx);
                            self.vim.write_block_register(None, text);
                            self.toast(self.lang().t("Блок скопирован", "Block copied"));
                        }
                        let cursor = self.vim_block_bounds().map(|(r0, _, c0, _)| {
                            let content = self.content.clone();
                            vim_offset_at_row_col(&content, r0, c0)
                        });
                        self.vim_exit_block(cx);
                        if let Some(cursor) = cursor {
                            self.set_vim_cursor(cursor, cx);
                        }
                        return true;
                    }
                    let range = self.ed_selected_range(cx);
                    if range.start != range.end {
                        let text = self.ed_selected_text(cx);
                        let linewise = self.vim.mode() == VimMode::VisualLine;
                        self.write_system_clipboard(text.clone(), cx);
                        self.vim.write_register(None, text, linewise, false);
                        self.toast(self.lang().t("Скопировано", "Copied"));
                        if matches!(self.vim.mode(), VimMode::Visual | VimMode::VisualLine) {
                            self.vim_exit_visual_start(cx);
                        }
                        return true;
                    }
                    return false;
                }
                "x" => {
                    if self.vim.mode() == VimMode::VisualBlock {
                        let text = self.vim_block_text();
                        if !text.is_empty() {
                            self.write_system_clipboard(text, cx);
                        }
                        self.vim_block_delete(window, cx);
                        return true;
                    }
                    let range = self.ed_selected_range(cx);
                    if range.start != range.end {
                        let text = self.ed_selected_text(cx);
                        let linewise = self.vim.mode() == VimMode::VisualLine;
                        self.write_system_clipboard(text, cx);
                        self.vim_push_undo(cx);
                        self.vim_delete_range(range.start, range.end, linewise, window, cx);
                        self.toast(self.lang().t("Вырезано", "Cut"));
                        if matches!(self.vim.mode(), VimMode::Visual | VimMode::VisualLine) {
                            self.vim_exit_visual_start(cx);
                        }
                        return true;
                    }
                    return false;
                }
                "r" if modifiers.control && !modifiers.shift => {
                    self.vim_redo_last(window, cx);
                    return true;
                }
                "d" if modifiers.control && !modifiers.shift => {
                    self.vim_page_move(true, true, window, cx);
                    return true;
                }
                "u" if modifiers.control && !modifiers.shift => {
                    self.vim_page_move(false, true, window, cx);
                    return true;
                }
                "f" if modifiers.control && !modifiers.shift => {
                    self.vim_page_move(true, false, window, cx);
                    return true;
                }
                "b" if modifiers.control && !modifiers.shift => {
                    self.vim_page_move(false, false, window, cx);
                    return true;
                }
                _ => return false,
            }
        }
        if modifiers.alt || modifiers.platform {
            return false;
        }
        // A mouse drag leaves its selection in the text input; Vim never saw
        // it. Adopt it as a visual selection so `d`/`y`/`v` act on what the
        // user highlighted instead of collapsing to the caret.
        if self.vim.mode() == VimMode::Normal
            && self.vim.visual().anchor().is_none()
            && self.vim_adopt_mouse_selection(cx)
            && key == "v"
        {
            // `v` on a mouse selection keeps it: entering Visual is the
            // whole point, so the key is consumed rather than toggling back.
            cx.notify();
            return true;
        }
        if self.vim.mode() == VimMode::Visual {
            return self.handle_visual_key(event, window, cx);
        }
        if self.vim.mode() == VimMode::VisualLine {
            return self.handle_visual_line_key(event, window, cx);
        }
        if self.vim.mode() == VimMode::VisualBlock {
            return self.handle_block_key(event, window, cx);
        }
        if self.vim.accept_count_key(key) {
            cx.notify();
            return true;
        }
        if let Some(pending) = self.vim.take_pending() {
            if let Some(object) = self.vim.take_text_object() {
                let cursor = self.vim_cursor(cx);
                let count = self.vim.operator_count().max(1) * self.vim.take_count().max(1);
                if let Some((start, end, linewise)) =
                    self.vim_object_range(object, key, cursor, count)
                {
                    let operator = pending;
                    self.vim_apply_operator(operator, start, end, linewise, window, cx);
                    if !self.vim.replaying() && matches!(operator, 'd' | 'c') {
                        self.vim.record_repeat(VimRepeat::Operator {
                            operator,
                            motion: format!("{object}{key}"),
                            count,
                        });
                        if operator == 'c' {
                            self.vim
                                .begin_change(&format!("{object}{key}"), count, linewise);
                        }
                    }
                } else {
                    self.toast("Неизвестный текстовый объект");
                }
                self.vim.clear_count();
                self.vim.set_operator_count(1);
                return true;
            }
            if matches!(
                pending,
                'd' | 'c' | 'y' | '>' | '<' | 'u' | 'U' | '~' | '=' | 'Q'
            ) {
                if self.vim.pending_find().is_some() {
                    let motion_count = self.vim.take_count().max(1);
                    let count = self.vim.operator_count().max(1) * motion_count;
                    self.vim.set_operator_count(1);
                    let command = self.vim.take_pending_find().unwrap_or('f');
                    if key.chars().count() == 1 {
                        let ch = key.chars().next().unwrap_or('\0');
                        self.vim.remember_find(command, ch);
                        let motion = format!("{command}{ch}");
                        if !self.vim_operator_motion(pending, &motion, count, window, cx) {
                            self.toast(format!("Символ не найден: {ch}"));
                        }
                    }
                    return true;
                }
                if self.vim.take_operator_g() {
                    let motion_count = self.vim.take_count().max(1);
                    let count = self.vim.operator_count().max(1) * motion_count;
                    self.vim.set_operator_count(1);
                    let motion = match key {
                        "g" => "gg",
                        "e" => "ge",
                        "E" => "gE",
                        _ => {
                            self.toast("Моушен не поддержан");
                            return true;
                        }
                    };
                    if !self.vim_operator_motion(pending, motion, count, window, cx) {
                        self.toast("Моушен не поддержан");
                    }
                    return true;
                }
                if key == "v" || key == "V" {
                    self.vim.set_force(key.chars().next());
                    self.vim.set_pending(Some(pending));
                    return true;
                }
                if key == "i" || key == "a" {
                    self.vim.set_text_object(key.chars().next());
                    self.vim.set_pending(Some(pending));
                    return true;
                }
                let motion_count = self.vim.take_count().max(1);
                let count = self.vim.operator_count().max(1) * motion_count;
                self.vim.set_operator_count(1);
                if key == "g" {
                    self.vim.set_operator_g(true);
                    self.vim.set_pending(Some(pending));
                    self.vim.set_operator_count(count);
                    return true;
                }
                if matches!(key, "f" | "F" | "t" | "T") {
                    self.vim
                        .set_pending_find(Some(key.chars().next().unwrap_or('f')));
                    self.vim.set_pending(Some(pending));
                    self.vim.set_operator_count(count);
                    return true;
                }
                let same = key.starts_with(pending);
                if same {
                    match pending {
                        'd' => self.vim_delete_lines(count, window, cx),
                        'y' => self.vim_yank_lines(count, cx),
                        'c' => {
                            self.vim_clear_lines(count, window, cx);
                            self.vim.begin_insert('i', self.ed_value(cx));
                            self.vim.set_mode(VimMode::Insert);
                            if !self.vim.replaying() {
                                self.vim.begin_change("", count, true);
                            }
                        }
                        _ => {}
                    }
                    if !self.vim.replaying() && matches!(pending, 'd' | 'c') {
                        self.vim.record_repeat(VimRepeat::DeleteLines {
                            operator: pending,
                            count,
                        });
                    }
                    if matches!(pending, '>' | '<') {
                        let right = pending == '>';
                        self.vim_shift_lines(right, count, window, cx);
                        if !self.vim.replaying() {
                            self.vim.record_repeat(VimRepeat::Indent { right, count });
                        }
                    }
                    if matches!(pending, 'u' | 'U' | '~' | '=' | 'Q') {
                        let text = self.content.clone();
                        let cursor = self.vim_cursor(cx);
                        let (start, _) = vim_line_bounds(&text, cursor);
                        let mut last = cursor;
                        for _ in 0..count.saturating_sub(1) {
                            let (_, line_end) = vim_line_bounds(&text, last);
                            if line_end >= text.len() {
                                break;
                            }
                            last = line_end + 1;
                        }
                        let (_, end) = vim_line_bounds(&text, last);
                        self.vim_apply_operator(pending, start, end, true, window, cx);
                        if !self.vim.replaying() && matches!(pending, 'u' | 'U' | '~' | 'Q') {
                            self.vim.record_repeat(VimRepeat::Operator {
                                operator: pending,
                                motion: String::new(),
                                count,
                            });
                        }
                    }
                    return true;
                }
                if self.vim_operator_motion(pending, key, count, window, cx) {
                    return true;
                }
                self.toast("Моушен не поддержан");
                return true;
            }
            match (pending, key) {
                ('g', "g") => {
                    let count = self.vim.take_count();
                    let text = self.content.clone();
                    let line = count.saturating_sub(1);
                    let offset = vim_line_offset(&text, line);
                    let target = vim_first_non_blank(&text, offset);
                    self.set_vim_cursor(target, cx);
                    return true;
                }
                ('g', "e") => {
                    let count = self.vim.take_count();
                    let text = self.content.clone();
                    let mut cursor = self.vim_cursor(cx);
                    for _ in 0..count {
                        cursor = vim_word_end_prev(&text, cursor);
                    }
                    self.set_vim_cursor(cursor, cx);
                    return true;
                }
                ('g', "E") => {
                    let count = self.vim.take_count();
                    let text = self.content.clone();
                    let mut cursor = self.vim_cursor(cx);
                    for _ in 0..count {
                        cursor = vim_big_word_end_prev(&text, cursor);
                    }
                    self.set_vim_cursor(cursor, cx);
                    return true;
                }
                ('g', "j") => {
                    let count = self.vim.take_count();
                    self.vim_display_move(true, count, window, cx);
                    return true;
                }
                ('g', "k") => {
                    let count = self.vim.take_count();
                    self.vim_display_move(false, count, window, cx);
                    return true;
                }
                ('g', "0") => {
                    let text = self.content.clone();
                    let cursor = self.vim_cursor(cx);
                    let (start, _) = vim_line_bounds(&text, cursor);
                    self.set_vim_cursor(start, cx);
                    return true;
                }
                ('g', "^") => {
                    let text = self.content.clone();
                    let cursor = self.vim_cursor(cx);
                    let target = vim_first_non_blank(&text, cursor);
                    self.set_vim_cursor(target, cx);
                    return true;
                }
                ('g', "$") => {
                    let text = self.content.clone();
                    let cursor = self.vim_cursor(cx);
                    let (start, end) = vim_line_bounds(&text, cursor);
                    let target = end.saturating_sub(1).max(start);
                    self.set_vim_cursor(target, cx);
                    return true;
                }
                ('g', "v") => {
                    self.vim_restore_visual(cx);
                    return true;
                }
                ('g', "u") => {
                    let motion_count = self.vim.take_count();
                    self.vim.set_operator_count(motion_count);
                    self.vim.set_pending(Some('u'));
                    return true;
                }
                ('g', "U") => {
                    let motion_count = self.vim.take_count();
                    self.vim.set_operator_count(motion_count);
                    self.vim.set_pending(Some('U'));
                    return true;
                }
                ('g', "~") => {
                    let motion_count = self.vim.take_count();
                    self.vim.set_operator_count(motion_count);
                    self.vim.set_pending(Some('~'));
                    return true;
                }
                ('g', "q") => {
                    let motion_count = self.vim.take_count();
                    self.vim.set_operator_count(motion_count);
                    self.vim.set_pending(Some('Q'));
                    return true;
                }
                ('z', "z" | "t" | "b") => {
                    self.vim_scroll_cursor(key, cx);
                    return true;
                }
                ('q', key) if key.chars().count() == 1 => {
                    if let Some(register) = key.chars().next() {
                        self.vim_recording = Some((register, Vec::new()));
                        self.toast(format!("Запись макроса @{register}"));
                    }
                    return true;
                }
                ('@', key) => {
                    let count = self.vim.take_count();
                    let register = if key == "@" {
                        self.vim_last_macro
                    } else if key.chars().count() == 1 {
                        key.chars().next()
                    } else {
                        None
                    };
                    if let Some(register) = register {
                        self.vim_play_macro(register, count, window, cx);
                    } else {
                        self.toast("Нет макроса");
                    }
                    return true;
                }
                ('f' | 'F' | 't' | 'T', key) if key.chars().count() == 1 => {
                    let command = pending;
                    let ch = key.chars().next().unwrap_or('\0');
                    let count = self.vim.take_count();
                    let forward = matches!(command, 'f' | 't');
                    let text = self.content.clone();
                    let cursor = self.vim_cursor(cx);
                    if let Some(found) = vim_find_char(&text, cursor, ch, forward, count) {
                        let target = match command {
                            't' => vim_char_prev(&text, found),
                            'T' => vim_char_next(&text, found),
                            _ => found,
                        };
                        self.set_vim_cursor(target, cx);
                        self.vim.remember_find(command, ch);
                    } else {
                        self.toast(format!("Символ не найден: {ch}"));
                    }
                    return true;
                }
                ('m', key) if key.chars().count() == 1 => {
                    if let Some(ch) = key.chars().next() {
                        let cursor = self.vim_cursor(cx);
                        self.vim.set_mark(ch, cursor);
                    }
                    return true;
                }
                ('\'', key) if key.chars().count() == 1 => {
                    if let Some(ch) = key.chars().next() {
                        if let Some(offset) = self.vim.mark(ch) {
                            let text = self.content.clone();
                            let (start, _) = vim_line_bounds(&text, offset);
                            let target = vim_first_non_blank(&text, start);
                            self.set_vim_cursor(target, cx);
                        } else {
                            self.toast("Метка не установлена");
                        }
                    }
                    return true;
                }
                ('`', key) if key.chars().count() == 1 => {
                    if let Some(ch) = key.chars().next() {
                        if let Some(offset) = self.vim.mark(ch) {
                            self.set_vim_cursor(offset, cx);
                        } else {
                            self.toast("Метка не установлена");
                        }
                    }
                    return true;
                }
                ('r', key) if key.chars().count() == 1 => {
                    let ch = key.chars().next().unwrap_or('\0');
                    let count = self.vim.take_count();
                    for _ in 0..count {
                        self.vim_replace_char(ch, window, cx);
                    }
                    if !self.vim.replaying() {
                        self.vim.record_repeat(VimRepeat::Replace { ch, count });
                    }
                    return true;
                }
                (' ', "e") => {
                    self.toggle_sidebar(cx);
                    return true;
                }
                (' ', "E") | (' ', "l") => {
                    self.toggle_live_preview(cx);
                    return true;
                }
                (' ', "/") => {
                    self.open_vault_search_with_query(None, window, cx);
                    return true;
                }
                _ => {
                    self.vim.clear_count();
                    self.vim.clear_force();
                    return true;
                }
            }
        }
        let explicit_count = self.vim.has_count();
        let count = self.vim.take_count();
        match key {
            "escape" => {
                self.vim.set_pending(None);
                self.vim.clear_pending_find();
                self.vim.set_operator_g(false);
                self.vim.clear_count();
            }
            "v" => {
                let cursor = self.vim_cursor(cx);
                self.vim.enter_visual(cursor);
                self.set_vim_visual(cursor, cx);
            }
            "i" => {
                self.vim_push_undo(cx);
                self.vim.begin_insert('i', self.ed_value(cx));
                self.vim.set_mode(VimMode::Insert);
            }
            "a" => {
                self.vim_push_undo(cx);
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                self.set_vim_cursor(vim_char_next(&text, cursor), cx);
                self.vim.begin_insert('i', self.ed_value(cx));
                self.vim.set_mode(VimMode::Insert);
            }
            "I" | "home" => {
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (start, _) = vim_line_bounds(&text, cursor);
                self.set_vim_cursor(start, cx);
                if key == "I" {
                    self.vim_push_undo(cx);
                    self.vim.begin_insert('i', self.ed_value(cx));
                    self.vim.set_mode(VimMode::Insert);
                }
            }
            "A" | "end" => {
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (_, end) = vim_line_bounds(&text, cursor);
                self.set_vim_cursor(end, cx);
                if key == "A" {
                    self.vim_push_undo(cx);
                    self.vim.begin_insert('i', self.ed_value(cx));
                    self.vim.set_mode(VimMode::Insert);
                }
            }
            "h" | "left" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                let (start, _) = vim_line_bounds(&text, cursor);
                for _ in 0..count {
                    if cursor > start {
                        cursor = vim_char_prev(&text, cursor);
                    }
                }
                self.set_vim_cursor(cursor, cx);
            }
            "l" | "right" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                let (start, end) = vim_line_bounds(&text, cursor);
                let limit = end.saturating_sub(1).max(start);
                for _ in 0..count {
                    if cursor < limit {
                        cursor = vim_char_next(&text, cursor);
                    }
                }
                self.set_vim_cursor(cursor, cx);
            }
            "j" | "down" => self.vim_vertical_move(true, count, window, cx),
            "k" | "up" => self.vim_vertical_move(false, count, window, cx),
            "w" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                for _ in 0..count {
                    cursor = vim_word_next(&text, cursor);
                }
                self.set_vim_cursor(cursor, cx);
            }
            "b" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                for _ in 0..count {
                    cursor = vim_word_prev(&text, cursor);
                }
                self.set_vim_cursor(cursor, cx);
            }
            "0" => {
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (start, _) = vim_line_bounds(&text, cursor);
                self.set_vim_cursor(start, cx);
            }
            "$" => {
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let mut line = cursor;
                for _ in 0..count.saturating_sub(1) {
                    let (_, end) = vim_line_bounds(&text, line);
                    if end >= text.len() {
                        break;
                    }
                    line = end + 1;
                }
                let (start, end) = vim_line_bounds(&text, line);
                let target = end.saturating_sub(1).max(start);
                self.set_vim_cursor(target, cx);
            }
            "G" => {
                let text = self.content.clone();
                let line = if count > 1 {
                    count.saturating_sub(1)
                } else {
                    vim_row_count(&text).saturating_sub(1)
                };
                let offset = vim_line_offset(&text, line);
                let target = vim_first_non_blank(&text, offset);
                self.set_vim_cursor(target, cx);
            }
            "g" => self.vim.set_pending(Some('g')),
            "d" | "c" | "y" => {
                let operator = key.chars().next().unwrap_or('d');
                self.vim.set_operator_count(count);
                self.vim.set_pending(Some(operator));
            }
            "=" => {
                self.vim.set_operator_count(count);
                self.vim.set_pending(Some('='));
            }
            "r" => self.vim.set_pending(Some('r')),
            ">" | "<" => self
                .vim
                .set_pending(Some(key.chars().next().unwrap_or('>'))),
            "m" => self.vim.set_pending(Some('m')),
            "q" => self.vim.set_pending(Some('q')),
            "z" => self.vim.set_pending(Some('z')),
            "@" => self.vim.set_pending(Some('@')),
            "f" | "F" | "t" | "T" => self
                .vim
                .set_pending(Some(key.chars().next().unwrap_or('f'))),
            ";" => self.vim_repeat_find(false, cx),
            "," => self.vim_repeat_find(true, cx),
            "|" => {
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (start, end) = vim_line_bounds(&text, cursor);
                let column = count.saturating_sub(1);
                let target = text[start..end]
                    .char_indices()
                    .nth(column)
                    .map(|(index, _)| start + index)
                    .unwrap_or(end);
                self.set_vim_cursor(target, cx);
            }
            "+" | "enter" => self.vim_line_boundary(true, count, cx),
            "-" => self.vim_line_boundary(false, count, cx),
            "'" => self.vim.set_pending(Some('\'')),
            "`" => self.vim.set_pending(Some('`')),
            "\"" => self.vim.begin_register_prefix(),
            "space" => self.vim.set_pending(Some(' ')),
            "u" => self.vim_undo_last(window, cx),
            "s" => {
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (_, line_end) = vim_line_bounds(&text, cursor);
                let mut end = cursor;
                for _ in 0..count {
                    end = vim_char_next(&text, end).min(line_end);
                }
                if end > cursor {
                    self.vim_push_undo(cx);
                    self.vim_delete_range(cursor, end, false, window, cx);
                }
                self.vim.begin_insert('i', self.ed_value(cx));
                self.vim.set_mode(VimMode::Insert);
                if !self.vim.replaying() {
                    self.vim.begin_change("l", count, false);
                }
            }
            "S" => {
                self.vim_clear_lines(count, window, cx);
                self.vim.begin_insert('i', self.ed_value(cx));
                self.vim.set_mode(VimMode::Insert);
                if !self.vim.replaying() {
                    self.vim.begin_change("", count, true);
                }
            }
            "X" => self.vim_delete_before(count, window, cx),
            "x" | "delete" => {
                self.vim_delete_chars(count, window, cx);
                if !self.vim.replaying() {
                    self.vim.record_repeat(VimRepeat::Operator {
                        operator: 'd',
                        motion: "l".to_owned(),
                        count,
                    });
                }
            }
            "o" => {
                self.vim_push_undo(cx);
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (_, end) = vim_line_bounds(&text, cursor);
                self.vim_insert_at(end, "\n", window, cx);
                self.vim.begin_insert('o', self.ed_value(cx));
                self.vim.set_mode(VimMode::Insert);
            }
            "O" => {
                self.vim_push_undo(cx);
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (start, _) = vim_line_bounds(&text, cursor);
                self.vim_insert_at(start, "\n", window, cx);
                self.vim.begin_insert('O', self.ed_value(cx));
                self.vim.set_mode(VimMode::Insert);
            }
            "p" | "P" => {
                let target = self.vim.take_register();
                let before = key == "P";
                self.vim_paste(target, before, count, window, cx);
                if !self.vim.replaying() {
                    self.vim.record_repeat(VimRepeat::Paste {
                        register: target,
                        before,
                        count,
                    });
                }
            }
            "e" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                for _ in 0..count {
                    cursor = vim_word_end(&text, cursor);
                }
                self.set_vim_cursor(cursor, cx);
            }
            "E" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                for _ in 0..count {
                    cursor = vim_big_word_end(&text, cursor);
                }
                self.set_vim_cursor(cursor, cx);
            }
            "W" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                for _ in 0..count {
                    cursor = vim_big_word_next(&text, cursor);
                }
                self.set_vim_cursor(cursor, cx);
            }
            "B" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                for _ in 0..count {
                    cursor = vim_big_word_prev(&text, cursor);
                }
                self.set_vim_cursor(cursor, cx);
            }
            "^" => {
                let text = self.content.clone();
                let cursor = vim_first_non_blank(&text, self.vim_cursor(cx));
                self.set_vim_cursor(cursor, cx);
            }
            "%" => {
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                if let Some(target) = vim_matching_bracket(&text, cursor) {
                    self.set_vim_cursor(target, cx);
                }
            }
            "(" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                for _ in 0..count {
                    cursor = vim_sentence_prev(&text, cursor);
                }
                self.set_vim_cursor(cursor, cx);
            }
            ")" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                for _ in 0..count {
                    cursor = vim_sentence_next(&text, cursor);
                }
                self.set_vim_cursor(cursor, cx);
            }
            "{" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                for _ in 0..count {
                    cursor = vim_paragraph_prev(&text, cursor);
                }
                self.set_vim_cursor(cursor, cx);
            }
            "}" => {
                let text = self.content.clone();
                let mut cursor = self.vim_cursor(cx);
                for _ in 0..count {
                    cursor = vim_paragraph_next(&text, cursor);
                }
                self.set_vim_cursor(cursor, cx);
            }
            "J" => {
                let joins = if count <= 1 { 1 } else { count - 1 };
                for _ in 0..joins {
                    self.vim_join_line(window, cx);
                }
                if !self.vim.replaying() {
                    self.vim.record_repeat(VimRepeat::Join { count });
                }
            }
            "~" => {
                for _ in 0..count {
                    self.vim_toggle_case(window, cx);
                }
                if !self.vim.replaying() {
                    self.vim.record_repeat(VimRepeat::Toggle { count });
                }
            }
            "D" | "C" | "Y" => {
                let operator = match key {
                    "D" => 'd',
                    "C" => 'c',
                    _ => 'y',
                };
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (_, end) = vim_line_bounds(&text, cursor);
                self.vim_apply_operator(operator, cursor, end, false, window, cx);
                if !self.vim.replaying() && matches!(operator, 'd' | 'c') {
                    self.vim.record_repeat(VimRepeat::Operator {
                        operator,
                        motion: "$".to_owned(),
                        count: 1,
                    });
                    if operator == 'c' {
                        self.vim.begin_change("$", 1, false);
                    }
                }
            }
            "H" => self.vim_viewport_move(false, count, false, window, cx),
            "L" => self.vim_viewport_move(true, count, false, window, cx),
            "M" => self.vim_viewport_move(true, 1, true, window, cx),
            "V" => self.begin_visual_line(count, cx),
            ":" | "/" | "?" => {
                let kind = key.chars().next().unwrap_or(':');
                let snapshot = self.content.clone();
                let cursor = self.vim_cursor(cx);
                self.vim.set_mode(VimMode::Command);
                self.vim.begin_command(kind, snapshot, cursor);
                cx.notify();
            }
            "n" => self.vim_search_next(false, cx),
            "N" => self.vim_search_next(true, cx),
            "*" => self.vim_word_search(true, cx),
            "#" => self.vim_word_search(false, cx),
            "R" => {
                self.vim_push_undo(cx);
                self.vim_replace_orig.clear();
                self.vim.begin_insert('R', self.ed_value(cx));
                self.vim.set_mode(VimMode::Replace);
            }
            "." => {
                self.vim_apply_repeat(if explicit_count { Some(count) } else { None }, window, cx);
            }
            "backspace" | "pageup" | "pagedown" => {}
            "tab" => return false,
            _ => {}
        }
        cx.notify();
        if key.chars().count() == 1 {
            true
        } else {
            matches!(
                key,
                "escape"
                    | "left"
                    | "right"
                    | "up"
                    | "down"
                    | "home"
                    | "end"
                    | "delete"
                    | "backspace"
                    | "enter"
                    | "pageup"
                    | "pagedown"
                    | "space"
            )
        }
    }

    fn handle_visual_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mapped = self.vim_normalize(event);
        let key = mapped.as_str();
        // Arrow keys and mouse drags update the input selection directly;
        // pull them back into the vim state before handling the next key.
        let (anchor, head) = self.vim_visual_pair(cx);
        self.vim.set_visual_selection(anchor, head);
        if key == "\"" {
            self.vim.begin_register_prefix();
            cx.notify();
            return true;
        }
        if key == "escape" || key == "v" {
            self.vim_exit_visual(cx);
            return true;
        }
        if key == "V" {
            let text = self.content.clone();
            let cursor = self.vim.visual().head();
            let (start, _) = vim_line_bounds(&text, cursor);
            self.vim.enter_visual_line(start, cursor);
            self.set_visual_line(cx);
            return true;
        }
        if let Some(pending) = self.vim.take_pending() {
            if matches!(pending, 'f' | 'F' | 't' | 'T') {
                if let Some(ch) = key.chars().next().filter(|_| key.chars().count() == 1) {
                    let count = self.vim.take_count();
                    let text = self.content.clone();
                    let cursor = self.vim.visual().head();
                    self.vim.remember_find(pending, ch);
                    if let Some(target) = self.vim_find_target(&text, cursor, pending, ch, count) {
                        self.set_vim_visual(target, cx);
                    }
                }
                cx.notify();
                return true;
            }
            if matches!(pending, 'i' | 'a') {
                let count = self.vim.take_count();
                let cursor = self.vim.visual().head();
                if let Some((start, end, _)) = self.vim_object_range(pending, key, cursor, count) {
                    let text = self.content.clone();
                    let head = if end > start {
                        vim_char_prev(&text, end).max(start)
                    } else {
                        start
                    };
                    self.vim.set_visual_selection(start, head);
                    self.set_vim_visual(head, cx);
                }
                cx.notify();
                return true;
            }
            if pending == 'g' && key == "g" {
                self.set_vim_visual(0, cx);
                return true;
            }
        }
        if self.vim.accept_count_key(key) {
            cx.notify();
            return true;
        }
        let count = self.vim.take_count();
        match key {
            "y" => {
                let text = self.ed_selected_text(cx);
                if !text.is_empty() {
                    self.vim_store(text, false, false, cx);
                    self.toast("Скопировано");
                }
                self.vim_exit_visual_start(cx);
            }
            "d" | "x" => {
                let range = self.ed_selected_range(cx);
                if range.start != range.end {
                    self.vim_push_undo(cx);
                    self.vim_delete_range(range.start, range.end, false, window, cx);
                }
                self.vim_exit_visual_start(cx);
            }
            "p" | "P" => {
                let target = self.vim.take_register();
                let value = self.vim_read_paste_register(target, cx);
                if value.text.is_empty() {
                    self.toast(self.lang().t("Буфер обмена пуст", "Clipboard is empty"));
                    return true;
                }
                let range = self.ed_selected_range(cx);
                if range.start != range.end {
                    self.vim_push_undo(cx);
                    self.vim_delete_range(range.start, range.end, false, window, cx);
                    self.vim_insert_at(range.start, &value.text, window, cx);
                }
                self.vim_exit_visual_start(cx);
            }
            "o" => {
                let head = self.vim.visual().head();
                if let Some(anchor) = self.vim.visual().anchor() {
                    self.vim.set_visual_selection(head, anchor);
                    self.set_vim_visual(anchor, cx);
                }
            }
            "i" | "a" => self
                .vim
                .set_pending(Some(key.chars().next().unwrap_or('i'))),
            "f" | "F" | "t" | "T" => self
                .vim
                .set_pending(Some(key.chars().next().unwrap_or('f'))),
            ";" | "," => {
                if let Some((cmd, ch)) = self.vim.last_find() {
                    let cmd = if key == "," {
                        invert_find_cmd(cmd)
                    } else {
                        cmd
                    };
                    let text = self.content.clone();
                    let cursor = self.vim.visual().head();
                    if let Some(target) = self.vim_find_target(&text, cursor, cmd, ch, count) {
                        self.set_vim_visual(target, cx);
                    }
                }
            }
            "~" | "u" | "U" => {
                let mode = key.chars().next().unwrap_or('~');
                self.vim_visual_case(mode, window, cx);
            }
            "h" | "left" => {
                let text = self.content.clone();
                let mut cursor = self.vim.visual().head();
                for _ in 0..count {
                    cursor = vim_char_prev(&text, cursor);
                }
                self.set_vim_visual(cursor, cx);
            }
            "l" | "right" => {
                let text = self.content.clone();
                let mut cursor = self.vim.visual().head();
                for _ in 0..count {
                    cursor = vim_char_next(&text, cursor);
                }
                self.set_vim_visual(cursor, cx);
            }
            "H" => self.vim_visual_viewport(false, count, false, window, cx),
            "L" => self.vim_visual_viewport(true, count, false, window, cx),
            "M" => self.vim_visual_viewport(true, 1, true, window, cx),
            "j" | "down" => self.vim_visual_display_move(true, count, window, cx),
            "k" | "up" => self.vim_visual_display_move(false, count, window, cx),
            "w" | "W" | "b" | "B" | "e" | "E" => {
                let text = self.content.clone();
                let mut cursor = self.vim.visual().head();
                for _ in 0..count {
                    cursor = match key {
                        "w" => vim_word_next(&text, cursor),
                        "W" => vim_big_word_next(&text, cursor),
                        "b" => vim_word_prev(&text, cursor),
                        "B" => vim_big_word_prev(&text, cursor),
                        "e" => vim_word_end(&text, cursor),
                        _ => vim_big_word_end(&text, cursor),
                    };
                }
                self.set_vim_visual(cursor, cx);
            }
            "0" => {
                let text = self.content.clone();
                let cursor = self.vim.visual().head();
                let (start, _) = vim_line_bounds(&text, cursor);
                self.set_vim_visual(start, cx);
            }
            "$" => {
                let text = self.content.clone();
                let cursor = self.vim.visual().head();
                let (_, end) = vim_line_bounds(&text, cursor);
                let end = if end > 0 {
                    vim_char_prev(&text, end)
                } else {
                    end
                };
                self.set_vim_visual(end, cx);
            }
            "G" => {
                let text = self.content.clone();
                let (start, _) = vim_line_bounds(&text, text.len());
                self.set_vim_visual(start, cx);
            }
            "g" => self.vim.set_pending(Some('g')),
            ">" => self.vim_visual_shift(true, window, cx),
            "<" => self.vim_visual_shift(false, window, cx),
            _ => {}
        }
        cx.notify();
        true
    }

    fn set_vim_visual(&mut self, cursor: usize, cx: &mut Context<Self>) {
        let Some(anchor) = self.vim.visual().anchor() else {
            return;
        };
        let text = self.content.clone();
        let cursor = cursor.min(text.len());
        self.vim.set_visual_head(cursor);
        let start = anchor.min(cursor);
        let mut end = anchor.max(cursor);
        if end < text.len() {
            end = vim_char_next(&text, end);
        }
        let reversed = cursor < anchor;
        self.ed_set_selected_range_with_direction(start..end, reversed, cx);
        cx.notify();
    }

    fn vim_scroll_cursor(&mut self, key: &str, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let row = vim_row_col(&text, cursor).0;
        if self.uses_live_editor() {
            let align = match key {
                "z" => tuff_live::ScrollAlign::Center,
                "t" => tuff_live::ScrollAlign::Top,
                _ => tuff_live::ScrollAlign::Bottom,
            };
            self.live_editor.update(cx, |state, cx| {
                state.scroll_to_line_align(row, align, cx);
            });
            cx.notify();
            return;
        }
        let (line_height, rows, current) = {
            let state = self.editor.read(cx);
            let Some(line_height) = state.line_height() else {
                return;
            };
            let Some(visible) = state.visible_row_range() else {
                return;
            };
            (
                line_height,
                visible.len().max(1) as f32,
                state.scroll_offset(),
            )
        };
        let target = match key {
            "z" => line_height * (row as f32 - rows / 2.0),
            "t" => line_height * row as f32,
            _ => line_height * (row as f32 + 1.0 - rows),
        }
        .max(gpui::px(0.));
        self.editor.update(cx, |state, cx| {
            state.set_scroll_offset(gpui::Point::new(current.x, target), cx);
        });
        cx.notify();
    }

    fn vim_type_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        match key {
            "enter" => {
                let cursor = self.vim_cursor(cx);
                self.vim_insert_at(cursor, "\n", window, cx);
            }
            "tab" => {
                let cursor = self.vim_cursor(cx);
                self.vim_insert_at(cursor, "\t", window, cx);
            }
            "backspace" => {
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (start, _) = vim_line_bounds(&text, cursor);
                if cursor > start {
                    let prev = vim_char_prev(&text, cursor);
                    self.ed_replace_range(prev..cursor, "", window, cx);
                    cx.notify();
                }
            }
            _ => {
                if let Some(ch) = event
                    .keystroke
                    .key_char
                    .clone()
                    .filter(|ch| !ch.is_empty())
                    .or_else(|| {
                        if key == "space" {
                            Some(" ".to_owned())
                        } else if key.chars().count() == 1 {
                            Some(key.to_owned())
                        } else {
                            None
                        }
                    })
                {
                    let cursor = self.vim_cursor(cx);
                    self.vim_insert_at(cursor, &ch, window, cx);
                }
            }
        }
    }

    fn vim_play_macro(
        &mut self,
        register: char,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = match self.vim_macros.get(&register) {
            Some(keys) => keys.clone(),
            None => {
                self.toast(format!("Макрос @{register} пуст"));
                return;
            }
        };
        if keys.is_empty() {
            self.toast(format!("Макрос @{register} пуст"));
            return;
        }
        if self.vim_macro_depth > 16 {
            self.toast("Слишком глубокая вложенность макросов");
            return;
        }
        let events: Vec<KeyDownEvent> = keys
            .into_iter()
            .map(|keystroke| KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            })
            .collect();
        self.vim_last_macro = Some(register);
        self.vim_macro_depth += 1;
        for _ in 0..count.max(1) {
            for event in &events {
                let handled = self.handle_vim_key(event, window, cx);
                if !handled && self.vim.mode() == VimMode::Insert {
                    self.vim_type_key(event, window, cx);
                }
            }
        }
        self.vim_macro_depth = self.vim_macro_depth.saturating_sub(1);
    }

    fn vim_find_target(
        &self,
        text: &str,
        cursor: usize,
        command: char,
        ch: char,
        count: usize,
    ) -> Option<usize> {
        let forward = matches!(command, 'f' | 't');
        let found = vim_find_char(text, cursor, ch, forward, count)?;
        Some(match command {
            't' => vim_char_prev(text, found),
            'T' => vim_char_next(text, found),
            _ => found,
        })
    }

    fn vim_repeat_find(&mut self, reverse: bool, cx: &mut Context<Self>) {
        let Some((command, ch)) = self.vim.last_find() else {
            self.toast("Нет последнего f/t");
            return;
        };
        let count = self.vim.take_count();
        let command = if reverse {
            invert_find_cmd(command)
        } else {
            command
        };
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        if let Some(target) = self.vim_find_target(&text, cursor, command, ch, count) {
            self.set_vim_cursor(target, cx);
        }
    }

    fn vim_line_boundary(&mut self, down: bool, count: usize, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let mut cursor = self.vim_cursor(cx);
        for _ in 0..count {
            let (start, end) = vim_line_bounds(&text, cursor);
            cursor = if down {
                if end < text.len() {
                    end + 1
                } else {
                    end
                }
            } else if start > 0 {
                let (previous, _) = vim_line_bounds(&text, start - 1);
                previous
            } else {
                start
            };
        }
        let target = vim_first_non_blank(&text, cursor);
        self.set_vim_cursor(target, cx);
    }

    fn vim_exit_block(&mut self, cx: &mut Context<Self>) {
        let last = if let (Some(anchor), Some(head)) = (
            self.vim.visual().block_anchor(),
            self.vim.visual().block_head(),
        ) {
            let text = self.content.clone();
            let anchor_offset = vim_offset_at_row_col(&text, anchor.0, anchor.1);
            let head_offset = vim_offset_at_row_col(&text, head.0, head.1);
            Some((anchor_offset, head_offset))
        } else {
            None
        };
        self.vim.leave_visual_block(last);
        self.vim_sync_readonly(cx);
        cx.notify();
    }

    fn vim_block_bounds(&self) -> Option<(usize, usize, usize, usize)> {
        self.vim.visual().block_bounds()
    }

    fn vim_block_start(&mut self, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let point = vim_row_col(&text, cursor);
        self.vim.enter_visual_block(point);
        self.vim_block_apply(cx);
    }

    fn vim_block_apply(&mut self, cx: &mut Context<Self>) {
        let Some((r0, r1, c0, c1)) = self.vim_block_bounds() else {
            return;
        };
        let head_row = self
            .vim
            .visual()
            .block_head()
            .map(|head| head.0)
            .unwrap_or(r0)
            .clamp(r0, r1);
        let text = self.content.clone();
        let mut order: Vec<usize> = (r0..=r1).collect();
        if let Some(index) = order.iter().position(|row| *row == head_row) {
            let head = order.remove(index);
            order.insert(0, head);
        }
        let mut ranges = Vec::new();
        for row in order {
            let start = vim_offset_at_row_col(&text, row, c0);
            let end = vim_offset_at_row_col(&text, row, c1 + 1);
            ranges.push(start..end.max(start));
        }
        if ranges.is_empty() {
            return;
        }
        self.ed_set_selections(&ranges, cx);
        self.vim_sync_readonly(cx);
        cx.notify();
    }

    fn vim_block_move_h(&mut self, right: bool, count: usize, cx: &mut Context<Self>) {
        let Some(head) = self.vim.visual().block_head() else {
            return;
        };
        let text = self.content.clone();
        let rows = vim_row_count(&text);
        let max_col = (0..rows)
            .map(|row| vim_line_chars(&text, row))
            .max()
            .unwrap_or(0);
        let col = if right {
            (head.1 + count).min(max_col)
        } else {
            head.1.saturating_sub(count)
        };
        self.vim.set_visual_block_head((head.0, col));
        self.vim_block_apply(cx);
    }

    fn vim_block_move_v(&mut self, down: bool, count: usize, cx: &mut Context<Self>) {
        let Some(head) = self.vim.visual().block_head() else {
            return;
        };
        let text = self.content.clone();
        let last = vim_row_count(&text).saturating_sub(1);
        let row = if down {
            (head.0 + count).min(last)
        } else {
            head.0.saturating_sub(count)
        };
        self.vim.set_visual_block_head((row, head.1));
        self.vim_block_apply(cx);
    }

    fn vim_block_text(&self) -> String {
        let Some((r0, r1, c0, c1)) = self.vim_block_bounds() else {
            return String::new();
        };
        let text = self.content.clone();
        let mut lines = Vec::new();
        for row in r0..=r1 {
            let start = vim_offset_at_row_col(&text, row, c0);
            let end = vim_offset_at_row_col(&text, row, c1 + 1);
            lines.push(text[start..end].to_string());
        }
        lines.join("\n")
    }

    fn vim_block_new_text(&self, replacement: Option<&[String]>) -> String {
        let Some((r0, r1, c0, c1)) = self.vim_block_bounds() else {
            return self.content.clone();
        };
        let text = self.content.clone();
        let mut lines: Vec<Vec<char>> = text
            .split('\n')
            .map(|line| line.chars().collect())
            .collect();
        for row in r0..=r1 {
            let Some(chars) = lines.get_mut(row) else {
                break;
            };
            let start = c0.min(chars.len());
            let end = (c1 + 1).min(chars.len());
            let insert = replacement
                .and_then(|lines| lines.get(row - r0))
                .cloned()
                .unwrap_or_default();
            let mut next: Vec<char> = chars[..start].to_vec();
            next.extend(insert.chars());
            next.extend(chars[end..].iter().copied());
            *chars = next;
        }
        lines
            .into_iter()
            .map(|line| line.into_iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn vim_block_begin_insert(
        &mut self,
        offsets: Vec<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim_push_undo(cx);
        self.vim.begin_visual_block_insert(offsets);
        self.vim.begin_insert('i', self.ed_value(cx));
        self.vim.set_mode(VimMode::Insert);
        self.vim_sync_readonly(cx);
        cx.notify();
    }

    fn vim_block_insert(&mut self, at_end: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((r0, r1, c0, c1)) = self.vim_block_bounds() else {
            return;
        };
        let text = self.content.clone();
        let mut offsets = Vec::new();
        for row in r0..=r1 {
            let column = if at_end {
                (c1 + 1).min(vim_line_chars(&text, row))
            } else {
                c0
            };
            offsets.push(vim_offset_at_row_col(&text, row, column));
        }
        self.vim_block_begin_insert(offsets, window, cx);
    }

    fn vim_block_type(&mut self, input: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(offsets) = self.vim.visual_block_insert().map(<[usize]>::to_vec) else {
            return;
        };
        if offsets.is_empty() {
            return;
        }
        let mut source = self.ed_value(cx);
        let mut sorted = offsets.clone();
        sorted.sort_unstable();
        for offset in sorted.iter().rev() {
            let offset = (*offset).min(source.len());
            if source.is_char_boundary(offset) {
                source.insert_str(offset, input);
            }
        }
        let new_offsets: Vec<usize> = offsets
            .iter()
            .map(|offset| (*offset + input.len()).min(source.len()))
            .collect();
        let cursor = new_offsets.first().copied().unwrap_or(0);
        self.vim.record_visual_block_input(new_offsets, input);
        self.vim_restore(VimSnapshot::new(source, cursor), window, cx);
        cx.notify();
    }

    fn vim_block_backspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(offsets) = self.vim.visual_block_insert().map(<[usize]>::to_vec) else {
            return;
        };
        if offsets.is_empty() {
            return;
        }
        let source = self.ed_value(cx);
        let mut result = source.clone();
        let mut new_offsets = offsets.clone();
        let mut order: Vec<usize> = (0..offsets.len()).collect();
        order.sort_by_key(|index| std::cmp::Reverse(offsets[*index]));
        for index in order {
            let offset = offsets[index].min(result.len());
            let start = vim_char_prev(&result, offset);
            if start < offset {
                let removed = offset - start;
                result.replace_range(start..offset, "");
                for next in new_offsets.iter_mut() {
                    if *next >= offset {
                        *next -= removed;
                    }
                }
            }
        }
        self.vim.record_visual_block_backspace(new_offsets.clone());
        let cursor = new_offsets.first().copied().unwrap_or(0);
        self.vim_restore(VimSnapshot::new(result, cursor), window, cx);
        cx.notify();
    }

    fn vim_block_finish_insert(&mut self, cx: &mut Context<Self>) {
        let (typed, offsets) = self.vim.finish_visual_block_insert();
        if !typed.is_empty() {
            self.vim.record_repeat(VimRepeat::Insert {
                kind: 'i',
                text: typed,
            });
        }
        if let Some(offset) = offsets.first().copied() {
            let text = self.content.clone();
            let (start, _) = vim_line_bounds(&text, offset.min(text.len()));
            let target = if offset > start {
                vim_char_prev(&text, offset.min(text.len()))
            } else {
                start
            };
            self.vim.set_mode(VimMode::Normal);
            self.set_vim_cursor(target, cx);
        } else {
            self.vim.set_mode(VimMode::Normal);
        }
        self.vim_sync_readonly(cx);
        cx.notify();
    }

    fn vim_block_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((r0, _, c0, _)) = self.vim_block_bounds() else {
            return;
        };
        self.vim_push_undo(cx);
        let new_text = self.vim_block_new_text(None);
        let cursor = vim_offset_at_row_col(&new_text, r0, c0);
        self.vim_restore(VimSnapshot::new(new_text, cursor), window, cx);
        self.vim_exit_block(cx);
    }

    fn vim_block_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((r0, r1, c0, _)) = self.vim_block_bounds() else {
            return;
        };
        self.vim_push_undo(cx);
        let new_text = self.vim_block_new_text(None);
        let mut offsets = Vec::new();
        for row in r0..=r1 {
            offsets.push(vim_offset_at_row_col(&new_text, row, c0));
        }
        let cursor = offsets.first().copied().unwrap_or(0);
        self.vim_restore(VimSnapshot::new(new_text, cursor), window, cx);
        self.vim_block_begin_insert(offsets, window, cx);
    }

    fn vim_block_yank(&mut self, cx: &mut Context<Self>) {
        let text = self.vim_block_text();
        if !text.is_empty() {
            let target = self.vim.take_register();
            if target.is_none() || matches!(target, Some('+') | Some('*')) {
                self.write_system_clipboard(text.clone(), cx);
            }
            self.vim.write_block_register(target, text);
            self.toast(self.lang().t("Блок скопирован", "Block copied"));
        }
        let cursor = self.vim_block_bounds().map(|(r0, _, c0, _)| {
            let text = self.content.clone();
            vim_offset_at_row_col(&text, r0, c0)
        });
        self.vim_exit_block(cx);
        if let Some(cursor) = cursor {
            self.set_vim_cursor(cursor, cx);
        }
    }

    fn vim_block_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.vim.take_register();
        let text = self.vim_read_paste_register(target, cx).text;
        if text.is_empty() {
            self.toast(self.lang().t("Буфер обмена пуст", "Clipboard is empty"));
            return;
        }
        let Some((r0, _, c0, _)) = self.vim_block_bounds() else {
            return;
        };
        self.vim_push_undo(cx);
        let chunks: Vec<String> = text.split('\n').map(str::to_string).collect();
        let new_text = self.vim_block_new_text(Some(&chunks));
        let cursor = vim_offset_at_row_col(&new_text, r0, c0);
        self.vim_restore(VimSnapshot::new(new_text, cursor), window, cx);
        self.vim_exit_block(cx);
    }

    fn handle_block_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mapped = self.vim_normalize(event);
        let key = mapped.as_str();
        if key == "\"" {
            self.vim.begin_register_prefix();
            cx.notify();
            return true;
        }
        if key == "escape" || (event.keystroke.modifiers.control && key == "[") {
            let text = self.content.clone();
            if let Some((r0, _, c0, _)) = self.vim_block_bounds() {
                let cursor = vim_offset_at_row_col(&text, r0, c0);
                self.vim_exit_block(cx);
                self.set_vim_cursor(cursor, cx);
            }
            return true;
        }
        if event.keystroke.modifiers.control
            || event.keystroke.modifiers.alt
            || event.keystroke.modifiers.platform
        {
            return false;
        }
        if self.vim.accept_count_key(key) {
            cx.notify();
            return true;
        }
        let count = self.vim.take_count();
        match key {
            "h" | "left" => self.vim_block_move_h(false, count, cx),
            "l" | "right" => self.vim_block_move_h(true, count, cx),
            "j" | "down" => self.vim_block_move_v(true, count, cx),
            "k" | "up" => self.vim_block_move_v(false, count, cx),
            "0" => {
                if let Some(head) = self.vim.visual().block_head() {
                    self.vim.set_visual_block_head((head.0, 0));
                    self.vim_block_apply(cx);
                }
            }
            "$" => {
                if let Some(head) = self.vim.visual().block_head() {
                    let text = self.content.clone();
                    let column = vim_line_chars(&text, head.0).saturating_sub(1);
                    self.vim.set_visual_block_head((head.0, column));
                    self.vim_block_apply(cx);
                }
            }
            "o" => {
                self.vim.swap_visual_block_ends();
                self.vim_block_apply(cx);
            }
            "y" => self.vim_block_yank(cx),
            "d" | "x" => self.vim_block_delete(window, cx),
            "c" | "s" => self.vim_block_change(window, cx),
            "I" | "i" => self.vim_block_insert(false, window, cx),
            "A" | "a" => self.vim_block_insert(true, window, cx),
            "p" | "P" => self.vim_block_paste(window, cx),
            "v" | "V" => self.vim_exit_block(cx),
            _ => {}
        }
        cx.notify();
        true
    }

    fn vim_restore_visual(&mut self, cx: &mut Context<Self>) {
        let Some((anchor, head, mode)) = self.vim.visual().last() else {
            self.toast("Нет последнего выделения");
            return;
        };
        self.vim.restore_visual(anchor, head, mode);
        if mode == VimMode::VisualBlock {
            let text = self.content.clone();
            self.vim
                .set_visual_block(vim_row_col(&text, anchor), vim_row_col(&text, head));
            self.vim_block_apply(cx);
            return;
        } else if mode == VimMode::VisualLine {
            self.set_visual_line(cx);
        } else {
            self.set_vim_visual(head, cx);
        }
        self.vim_sync_readonly(cx);
        cx.notify();
    }

    fn vim_exit_visual(&mut self, cx: &mut Context<Self>) {
        self.vim_exit_visual_to(None, cx);
    }

    fn vim_exit_visual_to(&mut self, cursor: Option<usize>, cx: &mut Context<Self>) {
        let head = if self.vim.mode() == VimMode::Visual {
            self.vim_visual_head(cx)
        } else {
            self.vim.visual().head()
        };
        let target = cursor.unwrap_or(head).min(self.content.len());
        let mode = self.vim.mode();
        self.vim.leave_visual(mode);
        self.ed_set_selected_range(target..target, cx);
        cx.notify();
    }

    /// Leave visual mode with the cursor on the first byte of the
    /// selection, like Vim does after yank/delete/paste.
    fn vim_exit_visual_start(&mut self, cx: &mut Context<Self>) {
        let (anchor, head) = if self.vim.mode() == VimMode::Visual {
            self.vim_visual_pair(cx)
        } else {
            (
                self.vim
                    .visual()
                    .anchor()
                    .unwrap_or_else(|| self.vim.visual().head()),
                self.vim.visual().head(),
            )
        };
        let target = anchor.min(head);
        self.vim_exit_visual_to(Some(target), cx);
    }

    pub(crate) fn vim_push_undo(&mut self, cx: &App) {
        let cursor = self.vim_cursor(cx);
        self.vim
            .push_undo(VimSnapshot::new(self.content.clone(), cursor));
    }

    fn vim_restore(&mut self, snapshot: VimSnapshot, window: &mut Window, cx: &mut Context<Self>) {
        let (text, cursor) = snapshot.into_parts();
        self.ed_set_value_and_cursor(text, cursor, window, cx);
        self.document_changed(cx);
        cx.notify();
    }

    pub(crate) fn vim_undo_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.vim_cursor(cx);
        let Some(previous) = self
            .vim
            .take_undo(VimSnapshot::new(self.content.clone(), cursor))
        else {
            self.toast("Нечего отменять");
            return;
        };
        self.vim_restore(previous, window, cx);
        self.toast("Отменено");
    }

    pub(crate) fn vim_redo_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.vim_cursor(cx);
        let Some(next) = self
            .vim
            .take_redo(VimSnapshot::new(self.content.clone(), cursor))
        else {
            self.toast("Нечего повторять");
            return;
        };
        self.vim_restore(next, window, cx);
        self.toast("Повторено");
    }

    fn vim_replace_char(&mut self, ch: char, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        if cursor >= text.len() {
            return;
        }
        let end = vim_char_next(&text, cursor);
        if end == cursor {
            return;
        }
        self.vim_push_undo(cx);
        self.ed_replace_range(cursor..end, &ch.to_string(), window, cx);
        self.set_vim_cursor(cursor, cx);
    }

    pub(crate) fn vim_on_enter(&mut self, cx: &mut Context<Self>) {
        if !self.config.editor.vim {
            return;
        }
        if self.vim.mode() == VimMode::Command {
            let command = self.vim.take_command();
            self.vim.set_mode(VimMode::Normal);
            if !command.is_empty() {
                self.vim.set_pending_command(Some(command));
            }
            self.vim.begin_command_cleanup();
            self.vim_sync_readonly(cx);
            cx.notify();
        }
    }

    pub fn run_pending_vim_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vim.take_command_cleanup() {
            let snapshot = self.vim.command().snapshot().to_owned();
            let cursor = self.vim.command().cursor();
            self.ed_set_value_and_cursor(snapshot, cursor, window, cx);
        }
        if let Some(command) = self.vim.take_pending_command() {
            self.execute_vim_command(&command, window, cx);
            self.vim_sync_readonly(cx);
        }
    }

    pub fn vim_sync_readonly(&mut self, cx: &mut Context<Self>) {
        let readonly = self.config.editor.vim && self.vim.mode() != VimMode::Insert;
        self.editor
            .update(cx, |state, cx| state.set_readonly(readonly, cx));
        self.live_editor.update(cx, |state, cx| {
            state.set_readonly(readonly);
            state.set_block_cursor(readonly, cx);
        });
    }

    fn vim_vertical_target(
        &self,
        text: &str,
        cursor: usize,
        down: bool,
        count: usize,
        column: Option<usize>,
    ) -> usize {
        let (line_start, line_end) = vim_line_bounds(text, cursor);
        let column =
            column.unwrap_or_else(|| text[line_start..cursor.min(line_end)].chars().count());
        let mut position = cursor;
        for _ in 0..count {
            let (line_start, line_end) = vim_line_bounds(text, position);
            if down {
                if line_end >= text.len() {
                    break;
                }
                let (next_start, next_end) = vim_line_bounds(text, line_end + 1);
                position = vim_offset_at_column(text, next_start, next_end, column);
            } else {
                if line_start == 0 {
                    break;
                }
                let (previous_start, previous_end) = vim_line_bounds(text, line_start - 1);
                position = vim_offset_at_column(text, previous_start, previous_end, column);
            }
        }
        position
    }

    fn vim_viewport_delta(
        &self,
        forward: bool,
        count: usize,
        middle: bool,
        cx: &App,
    ) -> Option<isize> {
        if self.uses_live_editor() {
            let state = self.live_editor.read(cx);
            let visible = state.visible_line_range()?;
            let rows = visible.len().max(1) as isize;
            let cur_line = state.buffer().byte_to_line(state.cursor()) as isize;
            let relative = (cur_line - visible.start as isize).clamp(0, rows - 1);
            let target = if middle {
                rows / 2
            } else if forward {
                rows - count as isize
            } else {
                count as isize - 1
            }
            .clamp(0, rows - 1);
            let mut delta = target - relative;
            if !middle && delta == 0 {
                delta = if forward { 1 } else { -1 };
            }
            return Some(delta);
        }
        let state = self.editor.read(cx);
        let geometry = state.prepaint_caret_geometry()?;
        let line_height = geometry.line_height().as_f32();
        if line_height <= 0.0 {
            return None;
        }
        let caret = geometry.cursor_bounds();
        let view = geometry.input_bounds();
        let rows = (view.size.height.as_f32() / line_height).floor().max(1.0) as isize;
        let relative =
            ((caret.origin.y.as_f32() - view.origin.y.as_f32()) / line_height).round() as isize;
        let relative = relative.clamp(0, rows - 1);
        let target = if middle {
            rows / 2
        } else if forward {
            rows - count as isize
        } else {
            count as isize - 1
        }
        .clamp(0, rows - 1);
        let mut delta = target - relative;
        if !middle && delta == 0 {
            delta = if forward { 1 } else { -1 };
        }
        Some(delta)
    }

    fn vim_viewport_move(
        &mut self,
        forward: bool,
        count: usize,
        middle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(delta) = self.vim_viewport_delta(forward, count, middle, cx) else {
            return;
        };
        if delta == 0 {
            return;
        }
        self.vim_display_move(delta > 0, delta.unsigned_abs(), window, cx);
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let target = vim_first_non_blank(&text, cursor);
        self.set_vim_cursor(target, cx);
    }

    fn vim_visual_viewport(
        &mut self,
        forward: bool,
        count: usize,
        middle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(delta) = self.vim_viewport_delta(forward, count, middle, cx) else {
            return;
        };
        self.vim_visual_rows(delta, true, window, cx);
    }

    fn vim_vertical_move(
        &mut self,
        down: bool,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.config.editor.j_k_visual {
            self.vim_display_move(down, count, window, cx);
            return;
        }
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let (start, end) = vim_line_bounds(&text, cursor);
        let column = self
            .vim
            .curswant()
            .unwrap_or_else(|| text[start..cursor.min(end)].chars().count());
        let target = self.vim_vertical_target(&text, cursor, down, count, Some(column));
        self.set_vim_cursor(target, cx);
        self.vim.set_curswant(column);
    }

    fn vim_page_move(
        &mut self,
        down: bool,
        half: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visible_rows = self
            .ed_visible_row_range(cx)
            .map(|range| range.len())
            .unwrap_or(24)
            .max(2);
        let rows = if half {
            (visible_rows / 2).max(1)
        } else {
            visible_rows.saturating_sub(2).max(1)
        };
        self.vim_display_move(down, rows, window, cx);
    }

    fn vim_display_move(
        &mut self,
        down: bool,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.uses_live_editor() {
            self.live_editor.update(cx, |state, cx| {
                for _ in 0..count {
                    if down {
                        state.move_down(false, cx);
                    } else {
                        state.move_up(false, cx);
                    }
                }
            });
            cx.notify();
            return;
        }
        for _ in 0..count {
            let action: Box<dyn Action> = if down {
                Box::new(MoveDown)
            } else {
                Box::new(MoveUp)
            };
            window.dispatch_action(action, cx);
        }
        cx.notify();
    }

    fn vim_visual_display_move(
        &mut self,
        down: bool,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta = if down {
            count as isize
        } else {
            -(count as isize)
        };
        self.vim_visual_rows(delta, false, window, cx);
    }

    fn vim_visual_rows(
        &mut self,
        delta: isize,
        first_non_blank: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if delta == 0 {
            return;
        }
        if self.uses_live_editor() {
            let head = self.vim.visual().head();
            let mut cursor = self.live_editor.update(cx, |state, cx| {
                state.set_selected_range(head..head, cx);
                for _ in 0..delta.unsigned_abs() {
                    if delta > 0 {
                        state.move_down(false, cx);
                    } else {
                        state.move_up(false, cx);
                    }
                }
                state.cursor()
            });
            if first_non_blank {
                cursor = vim_first_non_blank(&self.content, cursor);
            }
            self.set_vim_visual(cursor, cx);
            return;
        }
        let head = self.vim.visual().head();
        self.editor
            .update(cx, |state, cx| state.set_selected_range(head..head, cx));
        for _ in 0..delta.unsigned_abs() {
            let action: Box<dyn Action> = if delta > 0 {
                Box::new(MoveDown)
            } else {
                Box::new(MoveUp)
            };
            window.dispatch_action(action, cx);
        }
        let this = cx.entity().downgrade();
        window.defer(cx, move |_, cx| {
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    let mut cursor = this.editor.read(cx).cursor();
                    if first_non_blank {
                        cursor = vim_first_non_blank(&this.content, cursor);
                    }
                    this.set_vim_visual(cursor, cx);
                });
            }
        });
    }

    /// Backspace inside `:`/`/`/`?` command mode or `R` replace mode.
    ///
    /// In command mode it deletes the last typed character (or leaves command
    /// mode when the line is already empty). In `R` it steps back over one
    /// replacement and puts the character it overwrote back, or walks the
    /// cursor left at the end of the replacement history. In any other normal
    /// mode it does nothing — the text field's own binding would otherwise
    /// delete text under the block cursor, where a bare Backspace is a no-op
    /// in Vim.
    pub fn vim_backspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vim.mode() == VimMode::Command {
            self.vim_command_backspace(cx);
            return;
        }
        if self.vim.mode() != VimMode::Replace {
            return;
        }
        let text = self.ed_value(cx);
        if let Some((pos, orig)) = self.vim_replace_orig.pop() {
            if pos <= text.len() {
                let end = vim_char_next(&text, pos);
                if end > pos {
                    let repl = orig.map(|c| c.to_string()).unwrap_or_default();
                    self.ed_replace_range(pos..end, &repl, window, cx);
                }
                self.set_vim_cursor(pos, cx);
            }
        } else {
            let cursor = self.vim_cursor(cx);
            let (start, _) = vim_line_bounds(&text, cursor);
            if cursor > start {
                self.set_vim_cursor(vim_char_prev(&text, cursor), cx);
            }
        }
        cx.notify();
    }

    fn handle_replace_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        if key == "escape" || (event.keystroke.modifiers.control && key == "[") {
            self.vim.set_mode(VimMode::Normal);
            self.vim_sync_readonly(cx);
            cx.notify();
            return true;
        }
        if event.keystroke.modifiers.control
            || event.keystroke.modifiers.alt
            || event.keystroke.modifiers.platform
        {
            return false;
        }
        if key == "enter" {
            let cursor = self.vim_cursor(cx);
            self.vim_insert_at(cursor, "\n", window, cx);
            return true;
        }
        if key == "backspace" {
            self.vim_backspace(window, cx);
            return true;
        }
        let ch = if key == "space" {
            Some(' ')
        } else if let Some(ch) = event
            .keystroke
            .key_char
            .as_deref()
            .filter(|value| value.chars().count() == 1)
            .and_then(|value| value.chars().next())
        {
            Some(ch)
        } else if key.chars().count() == 1 {
            if event.keystroke.modifiers.shift {
                vim_shift_key(key).chars().next()
            } else {
                key.chars().next()
            }
        } else {
            None
        };
        if let Some(ch) = ch {
            let text = self.ed_value(cx);
            let cursor = self.vim_cursor(cx);
            if cursor >= text.len() || text[cursor..].starts_with('\n') {
                self.vim_replace_orig.push((cursor, None));
                self.vim_insert_at(cursor, &ch.to_string(), window, cx);
            } else {
                let orig = text[cursor..].chars().next();
                self.vim_replace_orig.push((cursor, orig));
                let end = vim_char_next(&text, cursor);
                self.ed_replace_range(cursor..end, &ch.to_string(), window, cx);
                self.set_vim_cursor(cursor + ch.len_utf8(), cx);
            }
        }
        cx.notify();
        true
    }

    fn vim_command_backspace(&mut self, cx: &mut Context<Self>) {
        if self.vim.pop_command_char().is_none() {
            self.vim.set_mode(VimMode::Normal);
            self.vim.clear_command();
            self.vim_sync_readonly(cx);
        }
        self.refresh_vim_search_highlight(cx);
        cx.notify();
    }

    pub(crate) fn handle_vim_preview_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.vim.mode() == VimMode::Command {
            return self.handle_command_key(event, window, cx);
        }
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return false;
        }
        let mapped = self.vim_normalize(event);
        if self.pending_space && mapped == "/" {
            self.pending_space = false;
            self.open_vault_search_with_query(None, window, cx);
            return true;
        }
        match mapped.as_str() {
            ":" | "/" | "?" => {
                let kind = mapped.chars().next().unwrap_or('/');
                let snapshot = self.content.clone();
                let cursor = self.vim_cursor(cx);
                self.vim.set_mode(VimMode::Command);
                self.vim.begin_command(kind, snapshot, cursor);
                self.refresh_vim_search_highlight(cx);
                cx.notify();
                true
            }
            "n" => {
                self.vim_search_next(false, cx);
                cx.notify();
                true
            }
            "N" => {
                self.vim_search_next(true, cx);
                cx.notify();
                true
            }
            _ => false,
        }
    }

    fn handle_command_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let raw_key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let shifted = if modifiers.shift {
            Some(vim_shift_key(raw_key))
        } else {
            None
        };
        let key = shifted.as_deref().unwrap_or(raw_key);
        if raw_key == "escape" || (modifiers.control && raw_key == "[") || raw_key == "enter" {
            if raw_key == "enter" {
                let command = self.vim.take_command();
                self.vim.set_mode(VimMode::Normal);
                if !command.is_empty() {
                    self.execute_vim_command(&command, window, cx);
                } else {
                    self.refresh_vim_search_highlight(cx);
                }
                cx.notify();
            } else {
                self.vim.set_mode(VimMode::Normal);
                self.vim.clear_command();
                self.refresh_vim_search_highlight(cx);
                cx.notify();
            }
            return true;
        }
        if raw_key == "backspace" {
            self.vim_command_backspace(cx);
            return true;
        }
        if modifiers.control || modifiers.alt || modifiers.platform {
            return false;
        }
        if raw_key == "space" {
            self.vim.push_command_char(' ');
        } else if self.vim.command().is_search() {
            let ch = event
                .keystroke
                .key_char
                .as_deref()
                .filter(|value| value.chars().count() == 1)
                .and_then(|value| value.chars().next())
                .or_else(|| key.chars().next().filter(|_| key.chars().count() == 1));
            if let Some(ch) = ch {
                self.vim.push_command_char(ch);
            } else {
                return true;
            }
        } else {
            let normalized = self.vim_normalize(event);
            let ch = if normalized.chars().count() == 1 {
                normalized.chars().next()
            } else if key.chars().count() == 1 {
                key.chars().next()
            } else {
                None
            };
            if let Some(ch) = ch {
                self.vim.push_command_char(ch);
            } else {
                return true;
            }
        }
        if self.vim.command().is_search() {
            self.refresh_vim_search_highlight(cx);
        }
        cx.notify();
        true
    }

    fn execute_vim_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.vim.command().is_search() {
            let forward = self.vim.command().kind() == '/';
            self.vim.remember_search(command.to_owned(), forward);
            self.vim_search_from(command, forward, cx);
            return;
        }
        if let Ok(line) = command.parse::<usize>() {
            if line > 0 {
                let text = self.content.clone();
                let mut offset = 0;
                for _ in 1..line {
                    if let Some(index) = text[offset..].find('\n') {
                        offset += index + 1;
                    } else {
                        break;
                    }
                }
                self.set_vim_cursor(offset, cx);
            }
            return;
        }
        if let Some(rest) = command.strip_prefix("set ") {
            match rest.trim() {
                "ignorecase" => {
                    self.vim.set_ignore_case(true);
                    self.refresh_vim_search_highlight(cx);
                }
                "noignorecase" => {
                    self.vim.set_ignore_case(false);
                    self.refresh_vim_search_highlight(cx);
                }
                "wrap" | "nowrap" => {
                    let wrap = rest.trim() == "wrap";
                    self.editor
                        .update(cx, |state, cx| state.set_soft_wrap(wrap, window, cx));
                }
                _ => self.toast("Неизвестная опция"),
            }
            cx.notify();
            return;
        }
        if command == "noh" || command == "nohlsearch" {
            self.vim_search_hl = false;
            self.vim_search_matches.clear();
            self.vim_search_current = 0;
            self.sync_live_search_highlights(cx);
            cx.notify();
            return;
        }
        if command == "grep" || command.starts_with("grep ") {
            let query = command
                .strip_prefix("grep")
                .map(str::trim)
                .filter(|q| !q.is_empty());
            self.open_vault_search_with_query(query, window, cx);
            return;
        }
        if command == "sort" {
            self.vim_push_undo(cx);
            let had_trailing = self.content.ends_with('\n');
            let mut lines: Vec<&str> = self.content.lines().collect();
            lines.sort();
            let mut text = lines.join("\n");
            if had_trailing && !text.is_empty() {
                text.push('\n');
            }
            self.vim_restore_text(text, 0, window, cx);
            return;
        }
        if let Some(rest) = command.strip_prefix("e ") {
            let path = PathBuf::from(rest.trim());
            let path = if path.is_absolute() {
                path
            } else {
                self.vault_ops
                    .path()
                    .and_then(|path| path.parent())
                    .map(|parent| parent.join(&path))
                    .unwrap_or(path)
            };
            self.open_note(path, window, cx);
            return;
        }
        if command == "w" || command == "wq" || command == "x" {
            let ok = self.save(false, window, cx);
            if ok && command != "w" {
                window.defer(cx, |window, _| window.remove_window());
            }
            return;
        }
        if command == "q" || command == "q!" {
            if self.dirty && command != "q!" {
                self.toast("Есть несохранённые изменения: :q!");
            } else {
                window.defer(cx, |window, _| window.remove_window());
            }
            return;
        }
        if command.starts_with("s/") || command.starts_with("%s/") {
            let all = command.starts_with('%');
            let body = if all { &command[1..] } else { command };
            if let Some((pattern, replacement, flags)) = split_substitute_args(&body[2..]) {
                let global = flags.contains('g');
                self.vim_replace_in(&pattern, &replacement, global, !all, window, cx);
            } else {
                self.toast("Формат: :s/old/new/g");
            }
            return;
        }
        if command.starts_with("sp")
            || command.starts_with("vsp")
            || command.starts_with("tab")
            || command == "ls"
            || command == "bn"
            || command == "bp"
            || command == "bd"
            || command == "terminal"
            || command == "checkhealth"
            || command == "Lazy"
            || command == "Mason"
            || command == "marks"
            || command == "reg"
            || command.starts_with('!')
            || command.starts_with("r !")
        {
            self.toast("Эта команда в mdpad пока не поддерживается");
            return;
        }
        self.toast(format!("Неизвестная команда: {command}"));
    }

    fn vim_replace_in(
        &mut self,
        pattern: &str,
        replacement: &str,
        global: bool,
        line_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if pattern.is_empty() {
            return;
        }
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let (start, end) = if line_only {
            vim_line_bounds(&text, cursor)
        } else {
            (0, text.len())
        };
        let count = if global { usize::MAX } else { 1 };
        let replaced = text[start..end].replacen(pattern, replacement, count);
        if replaced == text[start..end] {
            self.toast("Не найдено");
            return;
        }
        self.vim_push_undo(cx);
        let mut next = String::with_capacity(text.len());
        next.push_str(&text[..start]);
        next.push_str(&replaced);
        next.push_str(&text[end..]);
        self.vim_restore_text(next, start, window, cx);
        self.toast("Заменено");
    }

    fn vim_search_ranges(&self, pattern: &str) -> Vec<(usize, usize)> {
        if self.vim.ignore_case() {
            crate::app::find_case_insensitive_ranges(&self.content, pattern)
        } else {
            crate::app::find_exact_ranges(&self.content, pattern)
        }
    }

    pub(crate) fn refresh_vim_search_highlight(&mut self, cx: &mut Context<Self>) {
        if !self.config.editor.vim {
            self.vim_search_matches.clear();
            self.vim_search_current = 0;
            self.sync_live_search_highlights(cx);
            return;
        }
        let pattern = if self.vim.mode() == VimMode::Command && self.vim.command().is_search() {
            self.vim.command().text().to_owned()
        } else if self.vim_search_hl {
            self.vim.search().unwrap_or_default().to_owned()
        } else {
            String::new()
        };
        if pattern.is_empty() {
            self.vim_search_matches.clear();
            self.vim_search_current = 0;
            self.sync_live_search_highlights(cx);
            return;
        }
        let matches = self.vim_search_ranges(&pattern);
        if matches.is_empty() {
            self.vim_search_matches.clear();
            self.vim_search_current = 0;
            self.sync_live_search_highlights(cx);
            return;
        }
        let cursor = self.vim_cursor(cx);
        let current = matches
            .iter()
            .position(|&(start, end)| start == cursor || (start <= cursor && cursor < end))
            .or_else(|| matches.iter().position(|&(start, _)| start > cursor))
            .unwrap_or(0);
        self.vim_search_matches = matches;
        self.vim_search_current = current;
        self.sync_live_search_highlights(cx);
    }

    fn vim_search_from(&mut self, pattern: &str, forward: bool, cx: &mut Context<Self>) {
        let matches = self.vim_search_ranges(pattern);
        if matches.is_empty() {
            self.vim_search_hl = false;
            self.vim_search_matches.clear();
            self.vim_search_current = 0;
            self.sync_live_search_highlights(cx);
            self.toast(format!("Не найдено: {pattern}"));
            return;
        }
        let cursor = self.vim_cursor(cx);
        let total = matches.len();
        let (idx, wrapped) = if forward {
            if let Some(idx) = matches.iter().position(|&(start, _)| start > cursor) {
                (idx, false)
            } else {
                (0, true)
            }
        } else if let Some(idx) = matches.iter().rposition(|&(start, _)| start < cursor) {
            (idx, false)
        } else {
            (total - 1, true)
        };
        let offset = matches[idx].0;
        self.vim_search_hl = true;
        self.vim_search_matches = matches;
        self.vim_search_current = idx;
        self.sync_live_search_highlights(cx);
        self.set_vim_cursor(offset, cx);
        let label = if wrapped && total > 1 {
            if forward {
                format!("{}/{} (с начала)", idx + 1, total)
            } else {
                format!("{}/{} (с конца)", idx + 1, total)
            }
        } else {
            format!("{}/{}", idx + 1, total)
        };
        self.toast(label);
    }

    fn vim_search_next(&mut self, reverse: bool, cx: &mut Context<Self>) {
        let Some(pattern) = self.vim.search().map(str::to_owned) else {
            self.toast("Нет поискового запроса");
            return;
        };
        let forward = if reverse {
            !self.vim.search_forward()
        } else {
            self.vim.search_forward()
        };
        self.vim_search_from(&pattern, forward, cx);
    }

    fn vim_word_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let Some((start, end)) = vim_word_object(&text, cursor, false, false, 1) else {
            return;
        };
        let pattern = text[start..end].to_owned();
        self.vim.remember_search(pattern.clone(), forward);
        self.vim_search_from(&pattern, forward, cx);
    }

    pub fn vim_paste_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        let Some(clipboard) = cx.read_from_clipboard() else {
            self.toast(lang.t("Буфер обмена пуст", "Clipboard is empty"));
            return;
        };
        for entry in clipboard.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    self.paste_image(image, window, cx);
                    return;
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.drop_image_paths(paths.paths(), window, cx);
                    return;
                }
                _ => {}
            }
        }
        let Some(text) = clipboard.text() else {
            self.toast(lang.t("Буфер обмена пуст", "Clipboard is empty"));
            return;
        };
        if text.is_empty() {
            return;
        }
        self.last_clipboard_sync = Some(text.clone());
        self.vim_push_undo(cx);
        match self.vim.mode() {
            VimMode::Visual | VimMode::VisualLine if self.config.editor.vim => {
                let range = self.ed_selected_range(cx);
                if range.start != range.end {
                    self.ed_replace_range(range.clone(), &text, window, cx);
                    self.vim_exit_visual_to(Some(range.start + text.len()), cx);
                } else {
                    let cursor = self.vim_cursor(cx);
                    self.vim_insert_at(cursor, &text, window, cx);
                    self.vim_exit_visual_to(Some(cursor + text.len()), cx);
                }
            }
            VimMode::VisualBlock if self.config.editor.vim => {
                self.vim_exit_block(cx);
                let cursor = self.vim_cursor(cx);
                self.vim_insert_at(cursor, &text, window, cx);
            }
            VimMode::Insert => {
                let range = self.ed_selected_range(cx);
                if range.start != range.end {
                    self.ed_replace_range(range, &text, window, cx);
                } else {
                    let cursor = self.vim_cursor(cx);
                    self.vim_insert_at(cursor, &text, window, cx);
                }
            }
            _ if !self.config.editor.vim => {
                let range = self.ed_selected_range(cx);
                if range.start != range.end {
                    self.ed_replace_range(range, &text, window, cx);
                } else {
                    let cursor = self.vim_cursor(cx);
                    self.vim_insert_at(cursor, &text, window, cx);
                }
            }
            _ => {
                let cursor = self.vim_cursor(cx);
                self.vim_insert_at(cursor, &text, window, cx);
            }
        }
        self.toast(lang.t("Вставлено из буфера", "Pasted from clipboard"));
    }

    pub fn vim_block_visual_command(&mut self, cx: &mut Context<Self>) {
        if self.vim.mode() == VimMode::Normal {
            self.vim_block_start(cx);
        }
    }

    pub fn vim_visual_line_command(&mut self, cx: &mut Context<Self>) {
        if !self.config.editor.vim {
            return;
        }
        match self.vim.mode() {
            VimMode::Normal => self.begin_visual_line(1, cx),
            VimMode::Visual => {
                let text = self.content.clone();
                let cursor = self.vim_cursor(cx);
                let (start, _) = vim_line_bounds(&text, cursor);
                self.vim.enter_visual_line(start, cursor);
                self.set_visual_line(cx);
            }
            VimMode::VisualLine => self.vim_exit_visual(cx),
            _ => {}
        }
        self.vim_sync_readonly(cx);
        cx.notify();
    }

    fn begin_visual_line(&mut self, count: usize, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let (start, _) = vim_line_bounds(&text, cursor);
        let target = self.vim_vertical_target(&text, cursor, true, count.saturating_sub(1), None);
        self.vim.enter_visual_line(start, target);
        self.set_visual_line(cx);
    }

    fn set_visual_line(&mut self, cx: &mut Context<Self>) {
        let Some(anchor) = self.vim.visual().anchor() else {
            return;
        };
        let text = self.content.clone();
        let line_target = self.vim.visual().line_target();
        let (anchor_start, anchor_end) = vim_line_bounds(&text, anchor);
        let (target_start, target_end) = vim_line_bounds(&text, line_target);
        let start = anchor_start.min(target_start);
        let mut end = anchor_end.max(target_end);
        if end < text.len() {
            end += 1;
        }
        self.vim.set_visual_head(line_target);
        let reversed = target_start < anchor_start;
        self.ed_set_selected_range_with_direction(start..end, reversed, cx);
        cx.notify();
    }

    fn handle_visual_line_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mapped = self.vim_normalize(event);
        let key = mapped.as_str();
        if key == "\"" {
            self.vim.begin_register_prefix();
            cx.notify();
            return true;
        }
        if key == "escape" || key == "V" {
            self.vim_exit_visual(cx);
            return true;
        }
        if key == "v" {
            let cursor = self.vim.visual().line_target();
            self.vim.enter_visual(cursor);
            self.set_vim_visual(cursor, cx);
            return true;
        }
        if self.vim.accept_count_key(key) {
            cx.notify();
            return true;
        }
        let count = self.vim.take_count();
        let text = self.content.clone();
        match key {
            "j" | "down" => {
                let target = self.vim_vertical_target(
                    &text,
                    self.vim.visual().line_target(),
                    true,
                    count,
                    None,
                );
                self.vim.set_visual_line_target(target);
                self.set_visual_line(cx);
            }
            "k" | "up" => {
                let target = self.vim_vertical_target(
                    &text,
                    self.vim.visual().line_target(),
                    false,
                    count,
                    None,
                );
                self.vim.set_visual_line_target(target);
                self.set_visual_line(cx);
            }
            "G" => {
                self.vim.set_visual_line_target(text.len());
                self.set_visual_line(cx);
            }
            "g" => {
                if self.vim.take_pending() == Some('g') {
                    self.vim.set_visual_line_target(0);
                    self.set_visual_line(cx);
                } else {
                    self.vim.set_pending(Some('g'));
                }
            }
            "y" => {
                let range = self.ed_selected_range(cx);
                if range.start != range.end {
                    self.vim_store(self.content[range.clone()].to_owned(), true, false, cx);
                    self.toast("Скопировано");
                }
                self.vim_exit_visual_start(cx);
            }
            "d" | "x" => {
                let range = self.ed_selected_range(cx);
                if range.start != range.end {
                    self.vim_push_undo(cx);
                    self.vim_delete_range(range.start, range.end, false, window, cx);
                }
                self.vim_exit_visual_start(cx);
            }
            "c" => {
                let range = self.ed_selected_range(cx);
                if range.start != range.end {
                    let text = self.content.clone();
                    let end = if text[range.clone()].ends_with('\n') {
                        range.end - 1
                    } else {
                        range.end
                    };
                    self.vim_push_undo(cx);
                    self.vim_delete_range(range.start, end, true, window, cx);
                }
                self.vim_exit_visual_to(Some(range.start), cx);
                self.vim.begin_insert('i', self.ed_value(cx));
                self.vim.set_mode(VimMode::Insert);
            }
            "p" | "P" => {
                let target = self.vim.take_register();
                let value = self.vim_read_paste_register(target, cx);
                if value.text.is_empty() {
                    self.toast(self.lang().t("Буфер обмена пуст", "Clipboard is empty"));
                    return true;
                }
                let range = self.ed_selected_range(cx);
                self.vim_push_undo(cx);
                if range.start != range.end {
                    self.vim_delete_range(range.start, range.end, true, window, cx);
                }
                self.vim_insert_at(range.start, &value.text, window, cx);
                self.vim_exit_visual_start(cx);
            }
            ">" => self.vim_visual_shift(true, window, cx),
            "<" => self.vim_visual_shift(false, window, cx),
            _ => {}
        }
        cx.notify();
        true
    }

    fn vim_visual_shift(&mut self, right: bool, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.ed_selected_range(cx);
        if range.start == range.end {
            return;
        }
        self.vim_exit_visual(cx);
        self.vim_shift_range(range.start, range.end, right, window, cx);
    }

    fn vim_store(&mut self, text: String, linewise: bool, delete: bool, cx: &App) {
        let target = self.vim.take_register();
        if matches!(target, Some('+') | Some('*')) || (target.is_none() && !delete) {
            self.write_system_clipboard(text.clone(), cx);
        }
        self.vim.write_register(target, text, linewise, delete);
    }

    fn vim_paste(
        &mut self,
        target: Option<char>,
        before: bool,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = self.vim_read_paste_register(target, cx);
        if value.text.is_empty() {
            self.toast(self.lang().t("Буфер обмена пуст", "Clipboard is empty"));
            return;
        }
        if value.blockwise {
            self.vim_paste_block(&value.text, before, window, cx);
            return;
        }
        self.vim_push_undo(cx);
        let source = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let linewise = value.linewise || value.text.ends_with('\n');
        let (line_start, line_end) = vim_line_bounds(&source, cursor);
        let mut text = value.text.repeat(count.max(1));
        let insert_at = if linewise {
            if before {
                line_start
            } else if line_end < source.len() {
                line_end + 1
            } else {
                line_end
            }
        } else {
            cursor
        };
        if linewise && !before && !source.is_empty() && line_end >= source.len() {
            // Pasting below the last line needs a preceding newline and the
            // register's own trailing newline is dropped, like Vim does.
            if let Some(trimmed) = text.strip_suffix('\n') {
                text = trimmed.to_owned();
            }
            text.insert(0, '\n');
        }
        self.vim_insert_at(insert_at, &text, window, cx);
    }

    fn vim_paste_block(
        &mut self,
        text: &str,
        before: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim_push_undo(cx);
        let source = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let (row, col) = vim_row_col(&source, cursor);
        let start_row = row + if before { 0 } else { 1 };
        let chunks: Vec<&str> = text.split('\n').collect();
        let mut lines: Vec<Vec<char>> = source
            .split('\n')
            .map(|line| line.chars().collect())
            .collect();
        for (index, chunk) in chunks.iter().enumerate() {
            let target = start_row + index;
            while lines.len() <= target {
                lines.push(Vec::new());
            }
            let line = &mut lines[target];
            while line.len() < col {
                line.push(' ');
            }
            let at = col.min(line.len());
            line.splice(at..at, chunk.chars());
        }
        let new_text = lines
            .into_iter()
            .map(|line| line.into_iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        let cursor = vim_offset_at_row_col(&new_text, start_row, col);
        self.vim_restore(VimSnapshot::new(new_text, cursor), window, cx);
    }

    fn vim_apply_repeat(
        &mut self,
        override_count: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repeat) = self.vim.begin_replay() else {
            self.toast("Нет изменения для повтора");
            return;
        };
        match repeat {
            VimRepeat::Operator {
                operator,
                motion,
                count,
            } => {
                let count = override_count.unwrap_or(count);
                let object_motion =
                    motion.chars().count() == 2 && matches!(motion.chars().next(), Some('i' | 'a'));
                if object_motion {
                    let mut chars = motion.chars();
                    let object = chars.next().unwrap_or('i');
                    let key = chars.next().unwrap_or('w').to_string();
                    let cursor = self.vim_cursor(cx);
                    if let Some((start, end, linewise)) =
                        self.vim_object_range(object, &key, cursor, count)
                    {
                        self.vim_apply_operator(operator, start, end, linewise, window, cx);
                    }
                } else {
                    self.vim_operator_motion(operator, &motion, count, window, cx);
                }
            }
            VimRepeat::DeleteLines { operator, count } => {
                let count = override_count.unwrap_or(count);
                match operator {
                    // counts are overridden by an explicit count before `.`
                    'd' => self.vim_delete_lines(count, window, cx),
                    'c' => {
                        self.vim_clear_lines(count, window, cx);
                        self.vim.begin_insert('i', self.ed_value(cx));
                        self.vim.set_mode(VimMode::Insert);
                    }
                    _ => {}
                }
            }
            VimRepeat::Replace { ch, count } => {
                let count = override_count.unwrap_or(count);
                for _ in 0..count {
                    self.vim_replace_char(ch, window, cx);
                }
            }
            VimRepeat::Toggle { count } => {
                let count = override_count.unwrap_or(count);
                for _ in 0..count {
                    self.vim_toggle_case(window, cx);
                }
            }
            VimRepeat::Join { count } => {
                let count = override_count.unwrap_or(count);
                let joins = if count <= 1 { 1 } else { count - 1 };
                for _ in 0..joins {
                    self.vim_join_line(window, cx);
                }
            }
            VimRepeat::Paste {
                register,
                before,
                count,
            } => self.vim_paste(
                register,
                before,
                override_count.unwrap_or(count),
                window,
                cx,
            ),
            VimRepeat::Change {
                motion,
                count,
                text,
            } => {
                let count = override_count.unwrap_or(count);
                let object_motion =
                    motion.chars().count() == 2 && matches!(motion.chars().next(), Some('i' | 'a'));
                if object_motion {
                    let mut chars = motion.chars();
                    let object = chars.next().unwrap_or('i');
                    let key = chars.next().unwrap_or('w').to_string();
                    let cursor = self.vim_cursor(cx);
                    if let Some((start, end, linewise)) =
                        self.vim_object_range(object, &key, cursor, count)
                    {
                        self.vim_apply_operator('c', start, end, linewise, window, cx);
                    }
                } else {
                    self.vim_operator_motion('c', &motion, count, window, cx);
                }
                let cursor = self.vim_cursor(cx);
                self.vim_insert_at(cursor, &text, window, cx);
                self.vim.set_mode(VimMode::Normal);
            }
            VimRepeat::ChangeLines { count, text } => {
                let count = override_count.unwrap_or(count);
                self.vim_delete_lines(count, window, cx);
                let cursor = self.vim_cursor(cx);
                self.vim_insert_at(cursor, &text, window, cx);
                self.vim.set_mode(VimMode::Normal);
            }
            VimRepeat::Indent { right, count } => {
                let count = override_count.unwrap_or(count);
                self.vim_shift_lines(right, count, window, cx);
            }
            VimRepeat::Insert { kind, text } => {
                self.vim_push_undo(cx);
                if kind == 'o' || kind == 'O' {
                    let source = self.content.clone();
                    let cursor = self.vim_cursor(cx);
                    let (start, end) = vim_line_bounds(&source, cursor);
                    let at = if kind == 'o' { end } else { start };
                    self.vim_insert_at(at, "\n", window, cx);
                }
                let cursor = self.vim_cursor(cx);
                self.vim_insert_at(cursor, &text, window, cx);
            }
        }
        self.vim.finish_replay();
        self.vim_sync_readonly(cx);
        cx.notify();
    }

    fn vim_apply_operator(
        &mut self,
        operator: char,
        start: usize,
        end: usize,
        linewise: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.content.clone();
        let (start, end) = if linewise {
            let (start, _) = vim_line_bounds(&text, start.min(text.len()));
            let last_probe = if end > start { end - 1 } else { start };
            let (_, last_end) = vim_line_bounds(&text, last_probe.min(text.len()));
            let end = if last_end < text.len() {
                last_end + 1
            } else {
                last_end
            };
            (start, end)
        } else {
            (start.min(text.len()), end.min(text.len()))
        };
        if start >= end {
            self.toast("Нет диапазона");
            return;
        }
        let yanked = text[start..end].to_owned();
        match operator {
            'y' => {
                self.vim_store(yanked, linewise, false, cx);
                self.set_vim_cursor(start, cx);
                self.toast("Скопировано");
            }
            'd' => {
                self.vim_push_undo(cx);
                self.vim_delete_range(start, end, linewise, window, cx);
                let current = self.ed_value(cx);
                let target = crate::vim::clamp_normal(&current, start);
                self.set_vim_cursor(target, cx);
            }
            'c' => {
                self.vim_push_undo(cx);
                let end = if linewise && end > start && text[start..end].ends_with('\n') {
                    end - 1
                } else {
                    end
                };
                self.vim_delete_range(start, end, linewise, window, cx);
                self.vim.begin_insert('i', self.ed_value(cx));
                self.vim.set_mode(VimMode::Insert);
            }
            '>' => self.vim_shift_range(start, end, true, window, cx),
            '<' => self.vim_shift_range(start, end, false, window, cx),
            'U' | 'u' | '~' => {
                self.vim_push_undo(cx);
                let slice = text[start..end].to_owned();
                let replaced = match operator {
                    'U' => slice.to_uppercase(),
                    'u' => slice.to_lowercase(),
                    _ => slice
                        .chars()
                        .map(|ch| {
                            if ch.is_uppercase() {
                                ch.to_lowercase().next().unwrap_or(ch)
                            } else {
                                ch.to_uppercase().next().unwrap_or(ch)
                            }
                        })
                        .collect(),
                };
                self.vim_replace_range(start, end, &replaced, window, cx);
                self.set_vim_cursor(start, cx);
            }
            'Q' => {
                let slice = text[start..end].to_owned();
                let formatted = crate::vim::reflow(&slice, 80);
                if formatted != slice {
                    self.vim_push_undo(cx);
                    self.vim_replace_range(start, end, &formatted, window, cx);
                }
                self.set_vim_cursor(start, cx);
            }
            '=' => {}
            _ => {}
        }
        cx.notify();
    }

    fn vim_motion(
        &self,
        text: &str,
        cursor: usize,
        key: &str,
        count: usize,
        operator: char,
    ) -> Option<(usize, MotionKind)> {
        let len = text.len();
        let repeat = |mut position: usize, step: fn(&str, usize) -> usize| {
            for _ in 0..count {
                position = step(text, position);
            }
            position
        };
        let mut key = key.to_owned();
        if key == ";" || key == "," {
            let (command, needle) = self.vim.last_find()?;
            let command = if key == "," {
                match command {
                    'f' => 'F',
                    'F' => 'f',
                    't' => 'T',
                    'T' => 't',
                    other => other,
                }
            } else {
                command
            };
            key = format!("{command}{needle}");
        }
        if key.chars().count() == 2 && matches!(key.chars().next(), Some('f' | 'F' | 't' | 'T')) {
            let mut chars = key.chars();
            let command = chars.next()?;
            let needle = chars.next()?;
            let forward = matches!(command, 'f' | 't');
            let found = vim_find_char(text, cursor, needle, forward, count)?;
            return match command {
                'f' => Some((found, MotionKind::Inclusive)),
                't' => Some((found, MotionKind::Exclusive)),
                'F' => Some((found, MotionKind::Exclusive)),
                'T' => Some((vim_char_next(text, found), MotionKind::Exclusive)),
                _ => None,
            };
        }
        match key.as_str() {
            "h" => Some((repeat(cursor, vim_char_prev), MotionKind::Exclusive)),
            "l" => {
                let (_, line_end) = vim_line_bounds(text, cursor);
                let limit = line_end.saturating_sub(1).max(cursor);
                Some((
                    repeat(cursor, vim_char_next).min(limit),
                    MotionKind::Exclusive,
                ))
            }
            "w" => {
                if operator == 'c' && vim_word_char_at(text, cursor) {
                    Some((repeat(cursor, vim_word_end), MotionKind::Inclusive))
                } else {
                    Some((repeat(cursor, vim_word_next), MotionKind::Exclusive))
                }
            }
            "W" => {
                if operator == 'c' && vim_non_blank_at(text, cursor) {
                    Some((repeat(cursor, vim_big_word_end), MotionKind::Inclusive))
                } else {
                    Some((repeat(cursor, vim_big_word_next), MotionKind::Exclusive))
                }
            }
            "e" => Some((repeat(cursor, vim_word_end), MotionKind::Inclusive)),
            "E" => Some((repeat(cursor, vim_big_word_end), MotionKind::Inclusive)),
            "b" => Some((repeat(cursor, vim_word_prev), MotionKind::Exclusive)),
            "B" => Some((repeat(cursor, vim_big_word_prev), MotionKind::Exclusive)),
            "ge" => Some((repeat(cursor, vim_word_end_prev), MotionKind::Exclusive)),
            "gE" => Some((repeat(cursor, vim_big_word_end_prev), MotionKind::Exclusive)),
            "0" => Some((vim_line_bounds(text, cursor).0, MotionKind::Exclusive)),
            "^" => Some((vim_first_non_blank(text, cursor), MotionKind::Exclusive)),
            "$" => {
                let mut line = cursor;
                for _ in 0..count.saturating_sub(1) {
                    let (_, end) = vim_line_bounds(text, line);
                    if end >= len {
                        break;
                    }
                    line = end + 1;
                }
                let (_, end) = vim_line_bounds(text, line);
                if count <= 1 {
                    Some((end, MotionKind::Exclusive))
                } else {
                    Some((end, MotionKind::Inclusive))
                }
            }
            "j" | "k" => {
                let target = self.vim_vertical_target(text, cursor, key == "j", count, None);
                let current_line = vim_row_col(text, cursor).0;
                let target_line = vim_row_col(text, target).0;
                if target_line == current_line {
                    None
                } else {
                    Some((target, MotionKind::Linewise))
                }
            }
            "gg" => {
                let line = count.saturating_sub(1);
                Some((vim_line_offset(text, line), MotionKind::Linewise))
            }
            "G" => {
                let last = vim_row_count(text).saturating_sub(1);
                let line = if count > 1 {
                    (count - 1).min(last)
                } else {
                    last
                };
                Some((vim_line_offset(text, line), MotionKind::Linewise))
            }
            "%" => {
                let other = vim_matching_bracket(text, cursor)?;
                Some((other, MotionKind::Inclusive))
            }
            "(" => Some((repeat(cursor, vim_sentence_prev), MotionKind::Exclusive)),
            ")" => Some((repeat(cursor, vim_sentence_next), MotionKind::Exclusive)),
            "n" | "N" => {
                let pattern = self.vim.search().map(str::to_owned)?;
                let forward = self.vim.search_forward() ^ (key == "N");
                let from = if forward {
                    vim_char_next(text, cursor)
                } else {
                    cursor
                };
                let target = vim_find_match(text, &pattern, from, forward, self.vim.ignore_case());
                let target = target?;
                Some((target, MotionKind::Exclusive))
            }
            "*" | "#" => {
                let pattern = self.vim.search().map(str::to_owned)?;
                let forward = key == "*";
                let from = if forward {
                    vim_char_next(text, cursor)
                } else {
                    cursor
                };
                let target = vim_find_match(text, &pattern, from, forward, self.vim.ignore_case())?;
                Some((target, MotionKind::Exclusive))
            }
            "}" => {
                let mut target = cursor;
                for _ in 0..count {
                    target = vim_paragraph_next(text, target);
                }
                if cursor <= vim_first_non_blank(text, cursor) {
                    let (target_start, target_end) = vim_line_bounds(text, target);
                    if target > cursor && text[target_start..target_end].trim().is_empty() {
                        target = vim_char_prev(text, target_start).max(cursor);
                    }
                    Some((target, MotionKind::Linewise))
                } else {
                    Some((target, MotionKind::Exclusive))
                }
            }
            "{" => {
                let mut target = cursor;
                for _ in 0..count {
                    target = vim_paragraph_prev(text, target);
                }
                if cursor <= vim_first_non_blank(text, cursor) {
                    let (target_start, target_end) = vim_line_bounds(text, target);
                    if target < cursor && text[target_start..target_end].trim().is_empty() {
                        target = vim_char_next(text, target_end).min(len);
                    }
                    Some((target, MotionKind::Linewise))
                } else {
                    Some((target, MotionKind::Exclusive))
                }
            }
            "+" | "enter" => {
                let mut target = cursor;
                for _ in 0..count {
                    let (_, end) = vim_line_bounds(text, target);
                    if end >= len {
                        return None;
                    }
                    target = end + 1;
                }
                Some((vim_first_non_blank(text, target), MotionKind::Linewise))
            }
            "-" => {
                let mut target = cursor;
                for _ in 0..count {
                    let (start, _) = vim_line_bounds(text, target);
                    if start == 0 {
                        return None;
                    }
                    target = start - 1;
                }
                Some((vim_first_non_blank(text, target), MotionKind::Linewise))
            }
            _ => None,
        }
    }

    fn vim_operator_motion(
        &mut self,
        operator: char,
        key: &str,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let mut key = key.to_owned();
        if key == "*" || key == "#" {
            if let Some((start, end)) = vim_word_object(&text, cursor, false, false, 1) {
                self.vim
                    .remember_search(text[start..end].to_owned(), key == "*");
            }
            key = "n".to_owned();
        }
        let Some((target, mut kind)) = self.vim_motion(&text, cursor, &key, count, operator) else {
            return false;
        };
        if let Some(force) = self.vim.take_force() {
            kind = if force == 'V' {
                MotionKind::Linewise
            } else {
                MotionKind::Exclusive
            };
        }
        if kind != MotionKind::Linewise && target == cursor {
            return false;
        }
        let (start, end) = if kind == MotionKind::Linewise {
            let (current_start, _) = vim_line_bounds(&text, cursor);
            let (target_start, _) = vim_line_bounds(&text, target);
            let first = current_start.min(target_start);
            let last = current_start.max(target_start);
            let (_, last_end) = vim_line_bounds(&text, last);
            let end = if last_end < text.len() {
                last_end + 1
            } else {
                last_end
            };
            (first, end)
        } else {
            let forward = target >= cursor;
            let (start, target) = if forward {
                (cursor, target)
            } else {
                (target, cursor)
            };
            let mut end = target;
            if kind == MotionKind::Inclusive && forward {
                end = vim_char_next(&text, target);
                let (start_line, _) = vim_line_bounds(&text, start);
                let (target_line, target_end) = vim_line_bounds(&text, target);
                let target_is_last = vim_char_next(&text, target) >= target_end;
                if start == start_line
                    && target_is_last
                    && target_line != start_line
                    && target_end < text.len()
                {
                    end = target_end + 1;
                }
            }
            if kind == MotionKind::Exclusive
                && end > start
                && end > 0
                && text[..end].ends_with('\n')
            {
                let (start_line, _) = vim_line_bounds(&text, start);
                let crosses = text[start..end]
                    .bytes()
                    .filter(|byte| *byte == b'\n')
                    .count();
                if start > start_line || crosses == 1 {
                    end -= 1;
                }
            }
            (start, end.min(text.len()))
        };
        if start >= end {
            return false;
        }
        self.vim_apply_operator(
            operator,
            start,
            end,
            kind == MotionKind::Linewise,
            window,
            cx,
        );
        if !self.vim.replaying()
            && matches!(operator, 'd' | 'c' | '>' | '<' | 'u' | 'U' | '~' | 'Q')
        {
            self.vim.record_repeat(VimRepeat::Operator {
                operator,
                motion: key.to_owned(),
                count,
            });
            if operator == 'c' {
                self.vim
                    .begin_change(&key, count, kind == MotionKind::Linewise);
            }
        }
        true
    }

    fn vim_object_range(
        &self,
        object: char,
        key: &str,
        cursor: usize,
        count: usize,
    ) -> Option<(usize, usize, bool)> {
        let text = self.content.clone();
        let around = object == 'a';
        match key {
            "w" => vim_word_object(&text, cursor, around, false, count)
                .map(|(start, end)| (start, end, false)),
            "W" => vim_word_object(&text, cursor, around, true, count)
                .map(|(start, end)| (start, end, false)),
            "\"" => {
                vim_quote_object(&text, cursor, '"', around).map(|(start, end)| (start, end, false))
            }
            "'" => vim_quote_object(&text, cursor, '\'', around)
                .map(|(start, end)| (start, end, false)),
            "`" => {
                vim_quote_object(&text, cursor, '`', around).map(|(start, end)| (start, end, false))
            }
            "(" | ")" | "b" => vim_bracket_object_count(&text, cursor, '(', ')', around, count)
                .map(|(start, end)| (start, end, false)),
            "[" | "]" => vim_bracket_object_count(&text, cursor, '[', ']', around, count)
                .map(|(start, end)| (start, end, false)),
            "{" | "}" | "B" => vim_bracket_object_count(&text, cursor, '{', '}', around, count)
                .map(|(start, end)| (start, end, false)),
            "<" | ">" => vim_bracket_object_count(&text, cursor, '<', '>', around, count)
                .map(|(start, end)| (start, end, false)),
            "p" => {
                vim_paragraph_object(&text, cursor, around).map(|(start, end)| (start, end, true))
            }
            "s" => {
                let start = vim_sentence_start(&text, cursor);
                let end = vim_sentence_end(&text, start).max(vim_char_next(&text, start));
                if around {
                    let mut end = end;
                    while end < text.len() {
                        let ch = text[end..].chars().next()?;
                        if ch.is_whitespace() {
                            end = vim_char_next(&text, end);
                        } else {
                            break;
                        }
                    }
                    Some((start, end, false))
                } else {
                    Some((start, end, false))
                }
            }
            "t" => vim_tag_object(&text, cursor, around).map(|(start, end)| (start, end, false)),
            _ => None,
        }
    }

    fn vim_restore_text(
        &mut self,
        text: String,
        cursor: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ed_set_value_and_cursor(text, cursor, window, cx);
        self.document_changed(cx);
        cx.notify();
    }

    fn vim_join_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.content = self.ed_value(cx);
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let (start, end) = vim_line_bounds(&text, cursor);
        if end >= text.len() {
            return;
        }
        let (next_start, next_end) = vim_line_bounds(&text, end + 1);
        let next = &text[next_start..next_end];
        let trimmed = next.trim_start();
        let lead = next.len() - trimmed.len();
        let separator = if text[start..end].is_empty()
            || text[start..end].ends_with(' ')
            || text[start..end].ends_with('\t')
            || trimmed.starts_with(')')
        {
            ""
        } else {
            " "
        };
        self.vim_push_undo(cx);
        self.ed_replace_range(end..next_start + lead, separator, window, cx);
        self.set_vim_cursor(end, cx);
    }

    fn vim_visual_case(&mut self, mode: char, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.ed_selected_range(cx);
        if range.start == range.end {
            self.vim_exit_visual(cx);
            return;
        }
        let text = self.ed_value(cx);
        let Some(slice) = text.get(range.start..range.end) else {
            self.vim_exit_visual(cx);
            return;
        };
        let transformed: String = match mode {
            'u' => slice.to_lowercase(),
            'U' => slice.to_uppercase(),
            _ => slice
                .chars()
                .flat_map(|ch| {
                    if ch.is_uppercase() {
                        ch.to_lowercase().collect::<Vec<_>>()
                    } else {
                        ch.to_uppercase().collect::<Vec<_>>()
                    }
                })
                .collect(),
        };
        self.vim_push_undo(cx);
        self.ed_replace_range(range.start..range.end, &transformed, window, cx);
        self.vim_exit_visual_to(Some(range.start), cx);
    }

    fn vim_toggle_case(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        if cursor >= text.len() {
            return;
        }
        let end = vim_char_next(&text, cursor);
        let ch = text[cursor..end].chars().next().unwrap_or('\0');
        if ch == '\0' {
            return;
        }
        let toggled: String = if ch.is_uppercase() {
            ch.to_lowercase().collect()
        } else {
            ch.to_uppercase().collect()
        };
        self.vim_push_undo(cx);
        self.ed_replace_range(cursor..end, &toggled, window, cx);
        self.set_vim_cursor(end, cx);
    }

    fn vim_cursor(&self, cx: &App) -> usize {
        if self.uses_live_editor() {
            return self.live_editor.read(cx).cursor();
        }
        let state = self.editor.read(cx);
        let range = state.selected_range();
        if state.is_selection_reversed() {
            range.start
        } else {
            range.end
        }
    }

    fn set_vim_cursor(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.vim.clear_curswant();
        let text = self.ed_value(cx);
        let offset = offset.min(text.len());
        let offset = (0..=offset)
            .rev()
            .find(|offset| text.is_char_boundary(*offset))
            .unwrap_or(0);
        self.ed_set_selected_range(offset..offset, cx);
        cx.notify();
    }

    fn vim_delete_before(&mut self, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let (line_start, _) = vim_line_bounds(&text, cursor);
        let mut begin = cursor;
        for _ in 0..count {
            if begin > line_start {
                begin = vim_char_prev(&text, begin);
            }
        }
        if begin < cursor {
            self.vim_push_undo(cx);
            self.vim_delete_range(begin, cursor, false, window, cx);
            self.set_vim_cursor(begin, cx);
        }
    }

    fn vim_shift_lines(
        &mut self,
        right: bool,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let (start, end) = vim_line_bounds(&text, cursor);
        let mut last = cursor;
        for _ in 1..count {
            let (_, line_end) = vim_line_bounds(&text, last);
            if line_end >= text.len() {
                break;
            }
            last = line_end + 1;
        }
        let (_, end) = if count > 1 {
            vim_line_bounds(&text, last)
        } else {
            (start, end)
        };
        self.vim_shift_range(start, end, right, window, cx);
    }

    fn vim_shift_range(
        &mut self,
        start: usize,
        end: usize,
        right: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.content.clone();
        let first_row = vim_row_col(&text, start).0;
        let mut last_row = vim_row_col(&text, end.min(text.len())).0;
        if end > start && end <= text.len() && text[..end].ends_with('\n') {
            last_row = last_row.saturating_sub(1);
        }
        let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        for row in first_row..=last_row.min(lines.len().saturating_sub(1)) {
            let line = &mut lines[row];
            if right {
                line.insert_str(0, "    ");
            } else {
                let mut removed = 0;
                while removed < 4 && line.starts_with(' ') {
                    line.remove(0);
                    removed += 1;
                }
                if removed == 0 && line.starts_with('\t') {
                    line.remove(0);
                }
            }
        }
        let new_text = lines.join("\n");
        let cursor = vim_offset_at_row_col(&new_text, first_row, 0);
        let cursor = vim_first_non_blank(&new_text, cursor);
        self.vim_push_undo(cx);
        self.vim_restore(VimSnapshot::new(new_text, cursor), window, cx);
    }

    fn vim_delete_chars(&mut self, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let selection = self.ed_selected_range(cx);
        if selection.start != selection.end {
            self.vim_delete_range(selection.start, selection.end, false, window, cx);
            return;
        }
        let start = self.vim_cursor(cx);
        let (_, line_end) = vim_line_bounds(&text, start);
        let mut end = start;
        for _ in 0..count {
            end = vim_char_next(&text, end).min(line_end);
        }
        if end > start {
            self.vim_push_undo(cx);
            self.vim_delete_range(start, end, false, window, cx);
            let current = self.ed_value(cx);
            self.set_vim_cursor(crate::vim::clamp_normal(&current, start), cx);
        }
    }

    fn vim_delete_lines(&mut self, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let (start, first_end) = vim_line_bounds(&text, cursor);
        let mut end = first_end;
        let mut position = cursor;
        for _ in 0..count {
            let (_, line_end) = vim_line_bounds(&text, position);
            end = line_end;
            if line_end >= text.len() {
                break;
            }
            position = line_end + 1;
        }
        let (from, to) = if end >= text.len() && start > 0 {
            (start - 1, text.len())
        } else if end < text.len() {
            (start, end + 1)
        } else {
            (start, end)
        };
        if from == to {
            return;
        }
        self.vim_push_undo(cx);
        self.vim_delete_range(from, to, true, window, cx);
        let len = self.ed_value(cx).len();
        self.set_vim_cursor(from.min(len), cx);
    }

    fn vim_clear_lines(&mut self, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let cursor = self.vim_cursor(cx);
        let (start, mut end) = vim_line_bounds(&text, cursor);
        let mut position = cursor;
        for _ in 0..count {
            let (_, line_end) = vim_line_bounds(&text, position);
            end = line_end;
            if line_end >= text.len() {
                break;
            }
            position = line_end + 1;
        }
        if start == end {
            return;
        }
        self.vim_push_undo(cx);
        self.vim_delete_range(start, end, true, window, cx);
        self.set_vim_cursor(start, cx);
    }

    fn vim_yank_lines(&mut self, count: usize, cx: &mut Context<Self>) {
        let text = self.content.clone();
        let mut position = self.vim_cursor(cx);
        let mut yanked = String::new();
        for _ in 0..count {
            let (start, end) = vim_line_bounds(&text, position);
            yanked.push_str(&text[start..end]);
            yanked.push('\n');
            if end >= text.len() {
                break;
            }
            position = end + 1;
        }
        self.vim_store(yanked, true, false, cx);
        self.toast("Строка скопирована");
        cx.notify();
    }

    fn vim_replace_range(
        &mut self,
        start: usize,
        end: usize,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ed_replace_range(start..end, replacement, window, cx);
        cx.notify();
    }

    fn vim_delete_range(
        &mut self,
        start: usize,
        end: usize,
        linewise: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.content.clone();
        if let Some(yanked) = text.get(start..end) {
            self.vim_store(yanked.to_owned(), linewise, true, cx);
        }
        self.ed_replace_range(start..end, "", window, cx);
        cx.notify();
    }

    fn vim_insert_at(
        &mut self,
        offset: usize,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ed_insert_at(offset, text, window, cx);
        cx.notify();
    }
}
