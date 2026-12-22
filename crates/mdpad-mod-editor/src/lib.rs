use gpui_kit::component::input::Textarea;
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::*;
use gpui_kit::*;
use mdpad_core::app::{VimBackspace, VimBlockVisual, VimMode, VimPaste, VimVisualLine};
use mdpad_core::module::{Module, Slot};
use mdpad_core::MdPad;

pub struct Editor;

impl Module for Editor {
    fn id(&self) -> &'static str {
        "editor"
    }

    fn slot(&self) -> Option<Slot> {
        Some(Slot::Editor)
    }

    fn render(
        &self,
        _slot: Slot,
        width: Option<f32>,
        window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        app.run_pending_vim_command(window, cx);
        let colors = Theme::global(cx).colors;
        let layout = app.config().layout.clone();
        let ui = app.config().ui.clone();
        let lang = ui.lang();
        let background =
            mdpad_core::theme::color(&app.config().styles.editor.background, colors.background);

        let vim = app.vim_enabled();
        let vim_mode = app.vim_mode();
        let editor_state = app.editor_state().clone();
        let caret_color = colors.caret;
        let editor_background = Theme::global(cx)
            .highlight_theme
            .style
            .editor_background
            .unwrap_or(colors.background);
        let tokens = mdpad_core::theme::Tokens::get(cx);
        let selection_color = tokens.select_bg;
        let find_match_color = tokens.warn.opacity(0.24);
        let find_current_color = colors.primary.opacity(0.42);
        let find_highlight = app
            .find_highlight()
            .map(|(matches, current)| (matches.to_vec(), current));
        let mono_size = ui.mono_font_size;
        let block_cursor = vim && vim_mode != VimMode::Insert;
        let caret_offset = if block_cursor {
            app.vim_caret_offset(cx)
        } else {
            None
        };
        let command_line = app.vim_command_line();
        let search_count = app.vim_search_count();
        let editor_scrollbar = app.editor_scrollbar_context();
        // The column geometry comes from the slot width the workspace handed
        // this pane, never from the window: `left` hugs the slot start,
        // `center` centres on it, `full` spans it, and `preview_max_width`
        // caps the column in the first two.
        let column = width.map(|width| {
            mdpad_core::layout_spec::ContentColumn::new(
                width,
                &layout.content_align,
                layout.editor_padding,
                layout.preview_max_width.clamp(240., 1600.),
            )
        });
        let padding = column
            .as_ref()
            .map_or(layout.editor_padding, |column| column.padding);
        let use_live = app.uses_live_editor();
        let mut pane = div()
            .id("editor-pane")
            .debug_selector(|| "editor-pane".to_owned())
            // `vim-normal` is what binds the Vim keys (including Backspace, which
            // otherwise deletes text under the block cursor). Without Vim the
            // plain editing context applies, so the text field keeps its own
            // bindings; the mode still reads `Normal` there.
            .key_context(if !vim {
                "editor"
            } else if vim_mode == VimMode::Insert {
                "vim-insert"
            } else {
                "vim-normal"
            })
            .relative()
            .overflow_hidden()
            .h_full()
            .bg(background)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let handled = if this.vim_enabled() {
                    this.handle_vim_key(event, window, cx)
                } else if this.uses_live_editor() {
                    this.handle_live_image_paste(event, window, cx)
                } else {
                    false
                };
                this.vim_sync_readonly(cx);
                if handled {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &VimVisualLine, _, cx| {
                this.vim_visual_line_command(cx);
            }))
            .on_action(cx.listener(|this, _: &VimBlockVisual, _, cx| {
                this.vim_block_visual_command(cx);
            }))
            .on_action(cx.listener(|this, _: &VimPaste, window, cx| {
                this.vim_paste_clipboard(window, cx);
            }))
            .on_action(cx.listener(|this, _: &VimBackspace, window, cx| {
                this.vim_backspace(window, cx);
            }))
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.drop_image_paths(paths.paths(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.clear_sidebar_focus(cx)),
            );
        pane = match width {
            // A slot narrower than the pane (a HUD workspace between two fixed
            // rails at the 720 px window minimum) must squeeze the pane instead
            // of letting it paint over the rail: `min_w(0)` drops the automatic
            // min-content floor, which is the pane's own padding here.
            Some(width) => pane.w(px(width)).min_w(px(0.0)).flex_shrink(1.0),
            None => pane.flex_grow(1.0).flex_basis(px(0.0)).min_w(px(0.0)),
        };

        let pane = if use_live {
            let live_list = app.live_editor_state().read(cx).list_state();
            let editor_padding = app.config().layout.editor_padding;
            let content_width = column.as_ref().map(|c| c.width);
            let content_centered = column.as_ref().is_some_and(|c| c.centered);
            pane.child(
                div()
                    .absolute()
                    .inset_0()
                    .px(px(padding))
                    .pt(px(editor_padding))
                    .flex()
                    .when(content_centered, |row| row.justify_center())
                    .child({
                        let column_el =
                            div().h_full().debug_selector(|| "editor-column".to_owned());
                        match column.as_ref() {
                            Some(column) => column_el.w(px(column.width)),
                            None => column_el.w_full(),
                        }
                    }),
            )
            .child(
                div()
                    .size_full()
                    .debug_selector(|| "live-editor-view".to_owned())
                    .child(
                        tuff_live::LiveEditor::new(app.live_editor_state().clone())
                            .caret_override(caret_offset)
                            .content_padding(padding, editor_padding)
                            .content_column(content_width, content_centered),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .w(px(14.))
                    .child(gpui_kit::base::Scrollbar::vertical(&live_list).viewport_from_layout()),
            )
        } else {
            pane.px(px(padding))
                .pt(px(app.config().layout.editor_padding))
                .child(
                    div()
                        .w_full()
                        .h_full()
                        .flex()
                        .when(
                            column.as_ref().is_some_and(|column| column.centered),
                            |row| row.justify_center(),
                        )
                        .child({
                            let mut column_el =
                                div().h_full().debug_selector(|| "editor-column".to_owned());
                            column_el = match column {
                                Some(column) => column_el.w(px(column.width)),
                                None => column_el.w_full(),
                            };
                            column_el.child(
                                Textarea::new(app.editor_state())
                                    .appearance(false)
                                    .bordered(false)
                                    .h_full()
                                    .font_family(ui.mono_font_family.clone())
                                    .text_size(px(ui.mono_font_size)),
                            )
                        }),
                )
                .child(
                    canvas(
                        move |_, _, _| {},
                        move |canvas_bounds, _, window, cx| {
                            let state = editor_state.read(cx);
                            if let Some((matches, current)) = find_highlight.as_ref() {
                                for (ix, &(start, end)) in matches.iter().take(500).enumerate() {
                                    if let Some(bounds) = state.range_to_bounds(&(start..end)) {
                                        if bounds.bottom() <= canvas_bounds.top()
                                            || bounds.top() >= canvas_bounds.bottom()
                                        {
                                            continue;
                                        }
                                        let color = if ix == *current {
                                            find_current_color
                                        } else {
                                            find_match_color
                                        };
                                        window.paint_quad(fill(bounds, color));
                                    }
                                }
                            }
                            let Some(offset) = caret_offset else {
                                return;
                            };
                            let Some(line_height) = state.line_height() else {
                                return;
                            };
                            let value = state.value();
                            let offset = offset.min(value.len());
                            let end = offset
                                + value[offset..]
                                    .chars()
                                    .next()
                                    .map(char::len_utf8)
                                    .unwrap_or(0);
                            let (origin, width) = match state.range_to_bounds(&(offset..end)) {
                                Some(bounds) => (bounds.origin, bounds.size.width),
                                None => {
                                    // Empty lines have no laid-out glyph, so fall back
                                    // to the native caret position.
                                    let Some(geometry) = state.prepaint_caret_geometry() else {
                                        return;
                                    };
                                    (geometry.cursor_bounds().origin, px(mono_size * 0.6))
                                }
                            };
                            // A newline (or an empty line) has a zero-width glyph;
                            // keep the caret a full cell wide in that case.
                            let width = if width > px(1.) {
                                width
                            } else {
                                px(mono_size * 0.6)
                            };
                            let block = Bounds {
                                origin,
                                size: size(width, line_height),
                            };
                            window.paint_quad(fill(block, caret_color));
                            // The text input paints its own caret at the active
                            // end of the selection, which in visual modes is one
                            // character (or one line) past the Vim cursor. Cover
                            // it with the colour that field would have without a
                            // caret so only the block stays visible.
                            if state.presentation().focus_handle().is_focused(window) {
                                if let Some(geometry) = state.prepaint_caret_geometry() {
                                    let caret = geometry.cursor_bounds();
                                    let overlaps = caret.right() > block.left()
                                        && caret.left() < block.right()
                                        && caret.bottom() > block.top()
                                        && caret.top() < block.bottom();
                                    if !overlaps {
                                        let selection = state.selected_range();
                                        let inside_selection = selection.start != selection.end
                                            && state.is_selection_reversed();
                                        let color = if inside_selection {
                                            selection_color
                                        } else {
                                            editor_background
                                        };
                                        let mask = Bounds {
                                            origin: caret.origin,
                                            size: size(
                                                caret.size.width.max(px(2.)),
                                                geometry.line_height(),
                                            ),
                                        };
                                        if mask.bottom() > canvas_bounds.top()
                                            && mask.top() < canvas_bounds.bottom()
                                        {
                                            window.paint_quad(fill(mask, color));
                                        }
                                    }
                                }
                            }
                        },
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
                .when_some(editor_scrollbar, |pane, scroll_ctx| {
                    pane.child(
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .bottom_0()
                            .w(px(14.))
                            .child(
                                gpui_kit::base::Scrollbar::vertical(&scroll_ctx)
                                    .viewport_from_layout(),
                            ),
                    )
                })
        };

        Some(
            pane.when(command_line.is_some(), |pane| {
                let line = command_line.unwrap_or_default();
                let is_search = line.starts_with('/') || line.starts_with('?');
                let count_label =
                    is_search
                        .then_some(search_count)
                        .flatten()
                        .map(|(cur, total)| {
                            if total == 0 {
                                lang.t("0 совп.", "0 matches").to_owned()
                            } else {
                                format!("{}/{}", cur + 1, total)
                            }
                        });
                pane.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .px(px(8.))
                        .py(px(3.))
                        .bg(background)
                        .border_t_1()
                        .border_color(colors.border)
                        .flex()
                        .items_center()
                        .justify_between()
                        .font_family(ui.mono_font_family.clone())
                        .text_size(px(ui.mono_font_size))
                        .text_color(colors.foreground)
                        .child(line)
                        .when_some(count_label, |row, label| {
                            row.child(div().text_color(colors.muted_foreground).child(label))
                        }),
                )
            })
            .into_any_element(),
        )
    }
}
