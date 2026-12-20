//! Headless GPUI smoke tests for `LiveEditorState` and `LiveEditor`.

use gpui::{
    point, px, size, AnyWindowHandle, AppContext, Context, Entity, EntityInputHandler, IntoElement,
    ParentElement, Render, Styled, TestAppContext, Window,
};
use tuff_live::{LiveEditor, LiveEditorState, RevealPolicy};

struct Host {
    editor: Entity<LiveEditorState>,
}

impl Render for Host {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        LiveEditor::new(self.editor.clone())
    }
}

fn mount(cx: &mut TestAppContext, initial: &str) -> (AnyWindowHandle, Entity<LiveEditorState>) {
    let initial = initial.to_owned();
    let mut out: Option<Entity<LiveEditorState>> = None;
    let window = cx.open_window(size(px(800.), px(600.)), |_, cx| {
        let editor = cx.new(|cx| LiveEditorState::new(initial, cx));
        out = Some(editor.clone());
        Host { editor }
    });
    (window.into(), out.unwrap())
}

fn draw(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .expect("draw frame");
    cx.run_until_parked();
}

#[gpui::test]
fn read_until_focus_and_policy_switch(cx: &mut TestAppContext) {
    let (window, editor) = mount(cx, "## Title **bold**");

    // Initially unfocused: markers hidden in PerSpan even at cursor 0.
    editor.read_with(cx, |s, _| {
        assert!(!s.has_been_focused());
        assert_eq!(s.reveal_policy(), RevealPolicy::PerSpan);
    });
    draw(cx, window);

    // Focus latches `has_been_focused`.
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.focus(window, cx);
            assert!(s.has_been_focused());
            let mut theme = s.theme().clone();
            theme.heading_marks = false;
            s.set_theme(theme, cx);
            let p = s.projection_for_line(0);
            assert_eq!(p.visual_text, "## Title bold");

            s.set_reveal_policy(RevealPolicy::PerLine, cx);
            let p_line = s.projection_for_line(0);
            assert_eq!(p_line.visual_text, "## Title **bold**");

            s.set_reveal_policy(RevealPolicy::AlwaysRaw, cx);
            assert_eq!(s.projection_for_line(0).visual_text, "## Title **bold**");
        });
    })
    .unwrap();
}

#[gpui::test]
fn ime_input_and_cyrillic_editing(cx: &mut TestAppContext) {
    let (window, editor) = mount(cx, "Привет");
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.focus(window, cx);
            s.move_line_end(false, cx);
            // Simulate IME composition (`replace_and_mark_text_in_range`).
            s.replace_and_mark_text_in_range(None, " ми", None, window, cx);
            assert!(s.is_composing());
            assert_eq!(s.value(), "Привет ми");
            // Commit final text replacing marked range.
            s.replace_text_in_range(None, " мир!", window, cx);
            assert!(!s.is_composing());
            assert_eq!(s.value(), "Привет мир!");
            // Verify UTF-16 selection matches end of string.
            let sel = s.selected_text_range(true, window, cx).unwrap();
            assert_eq!(sel.range.start, "Привет мир!".encode_utf16().count());
            s.unmark_text(window, cx);
        });
    })
    .unwrap();
}

#[gpui::test]
fn navigation_selection_backspace_and_checkbox_preserves_caret(cx: &mut TestAppContext) {
    let (window, editor) = mount(cx, "- [ ] task\nsecond line");
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.focus(window, cx);
            s.move_doc_end(false, cx);
            let caret_before = s.cursor();
            assert_eq!(caret_before, s.value().len());

            // Toggling checkbox mutates exactly 1 byte and keeps caret on line 1.
            assert!(s.toggle_checkbox_at(2, cx));
            assert!(s.value().starts_with("- [x] task"));
            assert_eq!(s.cursor(), caret_before);

            // Shift-select last 4 chars ("line") and backspace.
            for _ in 0..4 {
                s.move_left(true, cx);
            }
            assert_eq!(s.selected_range().len(), 4);
            s.backspace(cx);
            assert_eq!(s.value(), "- [x] task\nsecond ");
        });
    })
    .unwrap();
}

#[gpui::test]
fn mouse_drag_freeze_invariant(cx: &mut TestAppContext) {
    let (window, editor) = mount(cx, "**bold** text");
    draw(cx, window);
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.focus(window, cx);
            s.move_doc_end(false, cx);
            let frozen_at = s.selected_range();
            s.mouse_down(point(px(20.), px(20.)), false, window, cx);
            assert!(s.is_dragging());
            assert_eq!(s.effective_selection(), &frozen_at);
            s.mouse_up(cx);
            assert!(!s.is_dragging());
        });
    })
    .unwrap();
}

#[gpui::test]
fn default_headings_hide_hash_when_inactive_and_code_block_selection_reveals_fences(
    cx: &mut TestAppContext,
) {
    let text = "# Heading\n\nBody\n\n```rust\nlet x = 1;\n```\n\nEnd";
    let (window, editor) = mount(cx, text);
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.focus(window, cx);
            let body_pos = text.find("Body").unwrap();
            s.set_selected_range(body_pos..body_pos, cx);

            // Inactive heading hides `# ` and scales above body font size.
            let h = s.projection_for_line(0);
            assert_eq!(h.visual_text, "Heading");
            assert!(s.theme().heading_font_size(1) > s.theme().font_size);

            // Moving cursor onto heading reveals dimmed `# `.
            s.set_selected_range(2..2, cx);
            let h_active = s.projection_for_line(0);
            assert_eq!(h_active.visual_text, "# Heading");
            assert!(h_active.styled_spans[0].style.muted_marker);

            // Inactive fenced code block collapses fences.
            let end_pos = text.len();
            s.set_selected_range(end_pos..end_pos, cx);
            assert!(s.projection_for_line(4).hide_entire_line);
            assert!(s.projection_for_line(6).hide_entire_line);

            // Selecting across the entire fenced code block uncollapses both fences.
            let code_start = text.find("```rust").unwrap();
            let code_end = text.find("```\n\nEnd").unwrap() + 3;
            s.set_selected_range(code_start..code_end, cx);
            assert!(!s.projection_for_line(4).hide_entire_line);
            assert!(!s.projection_for_line(5).hide_entire_line);
            assert!(!s.projection_for_line(6).hide_entire_line);
        });
    })
    .unwrap();
}

#[gpui::test]
fn wrapped_lines_in_narrow_column_do_not_overlap_following_lines(cx: &mut TestAppContext) {
    struct NarrowHost {
        editor: Entity<LiveEditorState>,
    }

    impl Render for NarrowHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            gpui::div()
                .w(px(260.))
                .h(px(400.))
                .child(LiveEditor::new(self.editor.clone()))
        }
    }

    let text = "> Long quoted line that definitely fits in an 800px window but must wrap across multiple rows inside a narrow 260px editor column.\n> Next line right after the wrapped quote.";
    let mut out: Option<Entity<LiveEditorState>> = None;
    let window: AnyWindowHandle = cx
        .open_window(size(px(800.), px(600.)), |_, cx| {
            let editor = cx.new(|cx| LiveEditorState::new(text, cx));
            out = Some(editor.clone());
            NarrowHost { editor }
        })
        .into();
    let editor = out.unwrap();

    draw(cx, window);
    draw(cx, window);

    editor.read_with(cx, |s, _| {
        let geom = s.geometry_cache();
        let geom = geom.borrow();
        let line0 = geom.get(&0).expect("line 0 painted");
        let line1 = geom.get(&1).expect("line 1 painted");
        assert!(
            line0.bounds.size.width <= px(261.),
            "line 0 must stay constrained to the narrow container, got {:?}",
            line0.bounds.size.width
        );
        assert!(
            line0.bounds.size.height > line0.line_height * 1.5,
            "line 0 must reserve height for multiple wrapped rows: h={:?}, lh={:?}",
            line0.bounds.size.height,
            line0.line_height
        );
        assert!(
            line1.bounds.top() >= line0.bounds.bottom() - px(0.5),
            "line 1 must not overlap wrapped line 0: line0 bottom={:?}, line1 top={:?}",
            line0.bounds.bottom(),
            line1.bounds.top()
        );
    });
}

#[gpui::test]
fn collapsed_widget_focuses_source_and_arrow_keys_unfold_math_block(cx: &mut TestAppContext) {
    struct StubMathProvider;

    impl tuff_live::BlockWidgetProvider for StubMathProvider {
        fn handles_math(&self) -> bool {
            true
        }

        fn render_block(
            &self,
            ctx: tuff_live::BlockWidgetContext<'_>,
            _window: &mut Window,
            _cx: &mut gpui::App,
        ) -> Option<gpui::AnyElement> {
            use gpui::IntoElement;
            if matches!(
                ctx.line_syntax.kind,
                tuff_live::LineKind::MathFence {
                    is_closing: false,
                    closed: true,
                    ..
                }
            ) && !ctx.active
            {
                Some(gpui::div().h(px(28.)).w(px(120.)).into_any_element())
            } else {
                None
            }
        }
    }

    let text = "Intro\n$$\na + b\n$$\nOutro";
    let (window, editor) = mount(cx, text);
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.set_widget_provider(Some(std::sync::Arc::new(StubMathProvider)), cx);
            s.focus(window, cx);
            s.set_selected_range(0..0, cx);
        });
    })
    .unwrap();
    draw(cx, window);

    editor.read_with(cx, |s, _| {
        assert!(s.projection_for_line(1).hide_entire_line);
        assert!(s.projection_for_line(2).hide_entire_line);
        assert!(s.projection_for_line(3).hide_entire_line);
    });

    // Moving cursor down onto the collapsed math block unfolds all of its lines.
    cx.update_window(window, |_, _, cx| {
        editor.update(cx, |s, cx| {
            s.move_down(false, cx);
        });
    })
    .unwrap();
    draw(cx, window);

    editor.read_with(cx, |s, _| {
        assert!(!s.projection_for_line(1).hide_entire_line);
        assert!(!s.projection_for_line(2).hide_entire_line);
        assert!(!s.projection_for_line(3).hide_entire_line);
    });

    // Clicking a collapsed block widget via focus_line also reveals its source.
    let outro_pos = text.find("Outro").unwrap();
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.set_selected_range(outro_pos..outro_pos, cx);
            assert!(s.projection_for_line(1).hide_entire_line);
            s.focus_line(1, window, cx);
        });
    })
    .unwrap();
    draw(cx, window);

    editor.read_with(cx, |s, _| {
        assert!(!s.projection_for_line(1).hide_entire_line);
        assert_eq!(s.cursor(), "Intro\n".len());
    });
}

#[gpui::test]
fn gfm_table_renders_widget_and_unfolds_on_cell_focus_or_arrow_entry(cx: &mut TestAppContext) {
    let text = "Intro\n| Name | Value |\n| :--- | ---: |\n| Alpha | 42 |\nOutro";
    let (window, editor) = mount(cx, text);
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.focus(window, cx);
            s.set_selected_range(0..0, cx);
        });
    })
    .unwrap();
    draw(cx, window);

    // Inactive table collapses raw rows and renders native table widget.
    editor.read_with(cx, |s, _| {
        assert!(s.projection_for_line(1).hide_entire_line);
        assert!(s.projection_for_line(2).hide_entire_line);
        assert!(s.projection_for_line(3).hide_entire_line);
    });
    let mut view = gpui::VisualTestContext::from_window(window, cx);
    let table_bounds = view.debug_bounds("live-table-widget");
    assert!(
        table_bounds.is_some_and(|b| b.size.width > px(80.) && b.size.height > px(30.)),
        "live-table-widget must render with non-zero bounds, got {table_bounds:?}"
    );
    drop(view);

    // Clicking a cell focuses directly at that cell's byte offset and unfolds the table.
    let val_offset = text.find("42").unwrap();
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.focus_offset(val_offset, window, cx);
        });
    })
    .unwrap();
    draw(cx, window);
    editor.read_with(cx, |s, _| {
        assert_eq!(s.cursor(), val_offset);
        assert!(!s.projection_for_line(1).hide_entire_line);
        assert!(!s.projection_for_line(2).hide_entire_line);
        assert!(!s.projection_for_line(3).hide_entire_line);
    });

    // Moving cursor up from Outro also unfolds the table.
    let outro_pos = text.find("Outro").unwrap();
    cx.update_window(window, |_, _, cx| {
        editor.update(cx, |s, cx| {
            s.set_selected_range(outro_pos..outro_pos, cx);
            assert!(s.projection_for_line(1).hide_entire_line);
            s.move_up(false, cx);
        });
    })
    .unwrap();
    draw(cx, window);
    editor.read_with(cx, |s, _| {
        assert!(!s.projection_for_line(1).hide_entire_line);
        assert!(!s.projection_for_line(3).hide_entire_line);
    });
}
