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

#[gpui::test]
fn gfm_table_cells_stay_within_table_bounds_and_do_not_overlap(cx: &mut TestAppContext) {
    let text = "Intro\n\
| Col | Value | Source |\n\
| --- | --- | --- |\n\
| C++ | **C++17** (`CMAKE_CXX_STANDARD 17`) very long description text | `CMakeLists.txt`, `libs/postgresConnector/CMakeLists.txt`, `spdlancet/CMakeLists.txt` |\n\
| Qt | Qt 5.15 (`find_package(Qt5 COMPONENTS Core Gui Widgets Sql Network)`) | `src/guiLancet/CMakeLists.txt`, `libs/postgresConnector/CMakeLists.txt` |\n\
Outro";
    struct NarrowHost {
        editor: Entity<LiveEditorState>,
    }
    impl Render for NarrowHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            gpui::div()
                .w(px(420.))
                .h(px(600.))
                .child(LiveEditor::new(self.editor.clone()))
        }
    }
    let window = cx.open_window(size(px(420.), px(600.)), |_, cx| {
        let editor = cx.new(|cx| {
            let mut s = LiveEditorState::new(text, cx);
            s.set_selected_range(0..0, cx);
            s
        });
        NarrowHost { editor }
    });
    let window: AnyWindowHandle = window.into();
    draw(cx, window);
    draw(cx, window);

    let mut view = gpui::VisualTestContext::from_window(window, cx);
    let table = view
        .debug_bounds("live-table-widget")
        .expect("live-table-widget drawn");
    let selectors = [
        [
            "live-table-cell-0-0",
            "live-table-cell-0-1",
            "live-table-cell-0-2",
        ],
        [
            "live-table-cell-1-0",
            "live-table-cell-1-1",
            "live-table-cell-1-2",
        ],
        [
            "live-table-cell-2-0",
            "live-table-cell-2-1",
            "live-table-cell-2-2",
        ],
    ];
    for row in selectors {
        let mut prev_right: Option<gpui::Pixels> = None;
        for sel in row {
            let cell = view
                .debug_bounds(sel)
                .unwrap_or_else(|| panic!("missing {sel}"));
            assert!(cell.size.height > px(0.), "{sel} has zero height: {cell:?}");
            assert!(
                cell.right() <= table.right() + px(1.),
                "{sel} overflows table right edge: cell={cell:?}, table={table:?}"
            );
            if let Some(prev_r) = prev_right {
                assert!(
                    prev_r <= cell.left() + px(1.),
                    "{sel} overlaps previous cell: prev_right={prev_r:?}, cell={cell:?}"
                );
            }
            prev_right = Some(cell.right());
        }
    }
}

#[gpui::test]
fn builtin_undo_redo_and_host_disable(cx: &mut TestAppContext) {
    let (window, editor) = mount(cx, "hello");
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.focus(window, cx);
            s.move_doc_end(false, cx);
            s.insert_text(" world", cx);
            assert_eq!(s.value(), "hello world");
            s.insert_text("!", cx);
            assert_eq!(s.value(), "hello world!");
            assert!(s.undo(cx));
            assert_eq!(s.value(), "hello world");
            assert!(s.undo(cx));
            assert_eq!(s.value(), "hello");
            assert!(s.redo(cx));
            assert_eq!(s.value(), "hello world");

            // Host can disable built-in history cleanly.
            s.set_builtin_history(false);
            s.insert_text("?", cx);
            assert!(!s.undo(cx));
            assert_eq!(s.value(), "hello world?");
        });
    })
    .unwrap();
}

#[gpui::test]
fn smart_lists_enter_continuation_exit_and_tab_indent(cx: &mut TestAppContext) {
    let (window, editor) = mount(cx, "- first\n1. one\n- [x] done");
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.focus(window, cx);
            // Unordered list continuation + empty-item exit.
            let p1 = "- first".len();
            s.set_selected_range(p1..p1, cx);
            s.insert_newline(cx);
            assert!(s.value().starts_with("- first\n- \n"));
            s.insert_newline(cx);
            assert!(s.value().starts_with("- first\n\n"));

            // Ordered list increments number.
            let p2 = s.value().find("1. one").unwrap() + "1. one".len();
            s.set_selected_range(p2..p2, cx);
            s.insert_newline(cx);
            assert!(s.value().contains("1. one\n2. \n"));

            // Task item continues unchecked.
            s.move_doc_end(false, cx);
            s.insert_newline(cx);
            assert!(s.value().ends_with("- [x] done\n- [ ] "));

            // Indent / outdent list item by 2 spaces.
            s.indent(cx);
            assert!(s.value().ends_with("\n  - [ ] "));
            s.outdent(cx);
            assert!(s.value().ends_with("\n- [ ] "));
        });
    })
    .unwrap();
}

#[gpui::test]
fn page_navigation_delete_word_forward_and_multiclick(cx: &mut TestAppContext) {
    let lines: Vec<String> = (0..40).map(|i| format!("line {i} alpha beta")).collect();
    let text = lines.join("\n");
    let (window, editor) = mount(cx, &text);
    draw(cx, window);

    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.focus(window, cx);
            s.set_selected_range(0..0, cx);
            s.page_down(false, cx);
            let after_down = s.buffer().byte_to_line(s.cursor());
            assert!(after_down > 0, "page_down must advance past line 0");
            s.page_up(false, cx);
            assert_eq!(s.buffer().byte_to_line(s.cursor()), 0);

            // Ctrl+Delete removes first word.
            s.delete_word_forward(cx);
            assert!(s.value().starts_with(" 0 alpha beta"));
        });
    })
    .unwrap();
    draw(cx, window);

    // Double-click selects word, triple-click selects entire line.
    let target_pos = editor.read_with(cx, |s, _| {
        let geom = s.geometry_cache();
        let geom = geom.borrow();
        let g = geom.get(&0).expect("line 0 painted");
        let idx = s.value().find("alpha").unwrap();
        let vis = g.projection.doc_to_visual(idx, tuff_live::Bias::Left);
        let local = g
            .wrapped
            .position_for_index(vis, g.line_height)
            .expect("glyph pos");
        point(
            g.text_origin.x + local.x + px(2.),
            g.text_origin.y + local.y + px(2.),
        )
    });
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.mouse_down_click(target_pos, false, false, 2, window, cx);
            assert_eq!(s.selected_text(), "alpha");
            s.mouse_down_click(target_pos, false, false, 3, window, cx);
            assert_eq!(s.selected_text(), " 0 alpha beta");
        });
    })
    .unwrap();
}

#[gpui::test]
fn ctrl_hover_sets_and_clears_link_tooltip(cx: &mut TestAppContext) {
    let text = "Open [docs](https://example.com) here";
    let (window, editor) = mount(cx, text);
    draw(cx, window);

    let link_pos = editor.read_with(cx, |s, _| {
        let geom = s.geometry_cache();
        let geom = geom.borrow();
        let g = geom.get(&0).expect("line 0 painted");
        let target = &g.projection.link_targets[0];
        let local = g
            .wrapped
            .position_for_index(target.visual.start, g.line_height)
            .expect("link glyph pos");
        point(
            g.text_origin.x + local.x + px(4.),
            g.text_origin.y + local.y + px(4.),
        )
    });

    // Without Ctrl: no tooltip.
    cx.update_window(window, |_, _, cx| {
        editor.update(cx, |s, cx| {
            s.update_hover(link_pos, false, cx);
            assert!(s.hovered_link().is_none());
        });
    })
    .unwrap();

    // With Ctrl: sets hovered link and renders tooltip.
    cx.update_window(window, |_, _, cx| {
        editor.update(cx, |s, cx| {
            s.update_hover(link_pos, true, cx);
            assert_eq!(
                s.hovered_link().map(|(url, wiki, _)| (url, wiki)),
                Some(("https://example.com", false))
            );
        });
    })
    .unwrap();
    draw(cx, window);
    let mut view = gpui::VisualTestContext::from_window(window, cx);
    assert!(view.debug_bounds("live-link-tooltip").is_some());
    drop(view);

    // Releasing Ctrl clears tooltip.
    cx.update_window(window, |_, _, cx| {
        editor.update(cx, |s, cx| {
            s.update_hover(link_pos, false, cx);
            assert!(s.hovered_link().is_none());
        });
    })
    .unwrap();
}
