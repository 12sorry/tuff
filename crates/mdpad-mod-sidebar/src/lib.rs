use std::path::{Path, PathBuf};

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::theme::{Theme, ThemeColor};
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::*;

use mdpad_core::i18n::Lang;
use mdpad_core::icons::{self, Icon};
use mdpad_core::module::{Module, SettingField, SettingKind, Slot};
use mdpad_core::theme::Tokens;
use mdpad_core::MdPad;

pub struct Sidebar;

#[derive(Clone)]
struct NodeDrag {
    path: PathBuf,
    name: String,
    is_dir: bool,
}

struct NodeDragPreview {
    name: String,
    is_dir: bool,
}

impl Render for NodeDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = gpui_kit::component::theme::Theme::global(cx).colors;
        let icon = if self.is_dir {
            Icon::Folder
        } else {
            Icon::Note
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .px(px(10.))
            .py(px(5.))
            .rounded(Theme::global(cx).radius)
            .bg(colors.background)
            .border_1()
            .border_color(colors.primary)
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(icons::icon(icon, 14., colors.primary))
            .child(self.name.clone())
    }
}

impl Module for Sidebar {
    fn id(&self) -> &'static str {
        "sidebar"
    }

    fn slot(&self) -> Option<Slot> {
        Some(Slot::Sidebar)
    }

    fn render_header(
        &self,
        width: Option<f32>,
        _window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let colors = Theme::global(cx).colors;
        let ui = app.config().ui.clone();
        let config = app.config();
        let background =
            mdpad_core::theme::color(&config.styles.sidebar.background, colors.background);
        let border = mdpad_core::theme::color(&config.styles.sidebar.border, colors.border);
        let side_right = config.layout.sidebar_side == "right";
        let width = width.unwrap_or(ui.regular() * 18.0);
        Some(
            div()
                .w(px(width))
                .flex_none()
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(background)
                .border_b_1()
                .border_color(border)
                .when(side_right, |header| {
                    header.border_l_1().border_color(border)
                })
                .when(!side_right, |header| {
                    header.border_r_1().border_color(border)
                })
                .debug_selector(|| "sidebar-header".to_owned())
                .child(panel_header(app, cx))
                .into_any_element(),
        )
    }

    fn settings(&self) -> Vec<SettingField> {
        vec![SettingField {
            key: "title",
            label: "Заголовок панели",
            label_en: Some("Panel title"),
            kind: SettingKind::Text { default: "" },
        }]
    }

    fn render(
        &self,
        _slot: Slot,
        width: Option<f32>,
        _window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let colors = Theme::global(cx).colors;
        let lang = app.lang();
        let ui = app.config().ui.clone();
        let config = app.config();
        let panel_background =
            mdpad_core::theme::color(&config.styles.sidebar.background, colors.background);
        let panel_border = mdpad_core::theme::color(&config.styles.sidebar.border, colors.border);
        let panel_padding = config.styles.sidebar.padding.unwrap_or(0.0);
        let regular = ui.regular();
        let small = ui.small();
        let glyphs = ui.glyph_icons;
        let scroll = if app.vault().is_some() {
            let rows_meta = app.sidebar_rows();
            let count = rows_meta.len();
            let radius = app.config().ui.radius;
            let cursor = app.sidebar_cursor();
            let renaming = app.rename_state();
            let current = app.current_path().map(Path::to_path_buf);
            uniform_list(
                "vault-scroll",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                    let _ = this;
                    let mut out = Vec::with_capacity(range.len());
                    for index in range {
                        let row = &rows_meta[index];
                        let focused = cursor == Some(index);
                        let editing = renaming
                            .as_ref()
                            .filter(|(path, _)| path == &row.path)
                            .map(|(_, input)| input);
                        if let Some(input) = editing {
                            out.push(rename_row(
                                row.is_dir, row.depth, input, regular, radius, &colors, glyphs,
                                focused, cx,
                            ));
                        } else if row.is_dir {
                            out.push(dir_row(
                                row.name.clone(),
                                row.depth,
                                row.open,
                                row.path.clone(),
                                regular,
                                radius,
                                glyphs,
                                &colors,
                                focused,
                                cx,
                            ));
                        } else {
                            let selected = current.as_deref() == Some(row.path.as_path());
                            out.push(note_row(
                                &row.name, "", row.depth, selected, focused, &row.path, regular,
                                small, radius, glyphs, &colors, cx,
                            ));
                        }
                    }
                    out
                }),
            )
            .w_full()
            .flex_1()
            .min_h_0()
            .h_full()
            .track_scroll(app.sidebar_scroll())
            .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .id("vault-scroll")
                .overflow_y_scroll()
                .child(
                    div()
                        .px(px(10.))
                        .pt(px(4.))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            Button::new("vault-settings")
                                .primary()
                                .small()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(row_icon(
                                            Icon::Settings,
                                            15.,
                                            colors.primary_foreground,
                                            glyphs,
                                        ))
                                        .child(lang.t("Настройки", "Settings")),
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
                        )
                        .child(
                            div()
                                .text_size(px(small))
                                // Secondary hints are small: use the dedicated,
                                // high-contrast token rather than muted_foreground,
                                // which is a surface tint in some themes.
                                .text_color(Tokens::get(cx).secondary_fg)
                                .child(lang.t(
                                    "Хранилище выбирается в настройках.",
                                    "Choose a vault folder in Settings.",
                                )),
                        ),
                )
                .into_any_element()
        };
        let width = width.unwrap_or(ui.regular() * 18.0);
        let side_right = config.layout.sidebar_side == "right";
        let unified = config.layout.toolbar_in_editor;
        let mut panel = div()
            .w(px(width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(panel_background)
            .on_drop::<NodeDrag>(cx.listener(|this, drag: &NodeDrag, window, cx| {
                if let Some(root) = this.vault().map(|vault| vault.root.clone()) {
                    this.move_node(drag.path.clone(), root, window, cx);
                }
            }))
            .drag_over::<NodeDrag>(move |style, _, _, _| {
                style.border_1().border_color(colors.primary)
            });
        if unified {
            let tree = div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .px(px(panel_padding))
                .child(scroll);
            panel = panel.child(tree);
        } else {
            panel = panel
                .when(side_right, |panel| {
                    panel.border_l_1().border_color(panel_border)
                })
                .when(!side_right, |panel| {
                    panel.border_r_1().border_color(panel_border)
                })
                .px(px(panel_padding))
                .child(
                    div()
                        .border_b_1()
                        .border_color(panel_border)
                        .child(panel_header(app, cx)),
                )
                .child(scroll);
        }
        Some(panel.into_any_element())
    }
}

/// Right-click menu for a note or folder row.
fn node_menu(
    path: PathBuf,
    is_dir: bool,
    mdpad: WeakEntity<MdPad>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |menu, _, cx| {
        let lang = mdpad
            .upgrade()
            .map(|m| m.read(cx).lang())
            .unwrap_or_default();
        let mut menu = menu;

        let open_path = path.clone();
        let open_entity = mdpad.clone();
        menu = menu.item(
            PopupMenuItem::new(if is_dir {
                lang.t("Развернуть/свернуть", "Expand/Collapse")
            } else {
                lang.t("Открыть", "Open")
            })
            .on_click(move |_, window, cx| {
                let path = open_path.clone();
                let _ = open_entity.update(cx, |this, cx| {
                    if is_dir {
                        this.toggle_expanded(path);
                    } else {
                        this.open_note(path, window, cx);
                        this.focus_editor(window, cx);
                    }
                });
            }),
        );

        if is_dir {
            let note_path = path.clone();
            let note_entity = mdpad.clone();
            menu = menu.item(
                PopupMenuItem::new(lang.t("Новая заметка", "New note")).on_click(
                    move |_, window, cx| {
                        let path = note_path.clone();
                        let _ = note_entity.update(cx, |this, cx| this.new_note(path, window, cx));
                    },
                ),
            );
            let folder_path = path.clone();
            let folder_entity = mdpad.clone();
            menu = menu.item(
                PopupMenuItem::new(lang.t("Новая папка", "New folder")).on_click(
                    move |_, window, cx| {
                        let path = folder_path.clone();
                        let _ =
                            folder_entity.update(cx, |this, cx| this.new_folder(path, window, cx));
                    },
                ),
            );
            menu = menu.separator();
        }

        let rename_path = path.clone();
        let rename_entity = mdpad.clone();
        menu = menu.item(
            PopupMenuItem::new(lang.t("Переименовать", "Rename")).on_click(move |_, window, cx| {
                let path = rename_path.clone();
                let _ = rename_entity
                    .update(cx, |this, cx| this.begin_rename(path, is_dir, window, cx));
            }),
        );

        let yank_entity = mdpad.clone();
        let yank_path = path.clone();
        menu = menu.item(PopupMenuItem::new(lang.t("Копировать", "Copy")).on_click(
            move |_, _, cx| {
                let path = yank_path.clone();
                let _ = yank_entity.update(cx, |this, cx| this.yank_node(path, false, cx));
            },
        ));

        let cut_entity = mdpad.clone();
        let cut_path = path.clone();
        menu = menu.item(PopupMenuItem::new(lang.t("Вырезать", "Cut")).on_click(
            move |_, _, cx| {
                let path = cut_path.clone();
                let _ = cut_entity.update(cx, |this, cx| this.yank_node(path, true, cx));
            },
        ));

        let paste_dir = if is_dir {
            Some(path.clone())
        } else {
            path.parent().map(std::path::Path::to_path_buf)
        };
        if let Some(dir) = paste_dir {
            let paste_entity = mdpad.clone();
            menu = menu.item(PopupMenuItem::new(lang.t("Вставить", "Paste")).on_click(
                move |_, window, cx| {
                    let dir = dir.clone();
                    let _ = paste_entity.update(cx, |this, cx| this.paste_node(dir, window, cx));
                },
            ));
        }

        let copy_entity = mdpad.clone();
        let copy_path = path.clone();
        menu = menu.item(
            PopupMenuItem::new(lang.t("Дублировать", "Duplicate")).on_click(
                move |_, window, cx| {
                    let path = copy_path.clone();
                    let _ =
                        copy_entity.update(cx, |this, cx| this.duplicate_node(path, window, cx));
                },
            ),
        );

        let yank_entity = mdpad.clone();
        let yank_path = path.clone();
        menu = menu.item(
            PopupMenuItem::new(lang.t("Копировать путь", "Copy path")).on_click(move |_, _, cx| {
                let path = yank_path.clone();
                let _ = yank_entity.update(cx, |this, cx| this.copy_node_path(path, cx));
            }),
        );

        menu = menu.separator();

        let delete_entity = mdpad.clone();
        let delete_path = path.clone();
        menu.item(
            PopupMenuItem::new(lang.t("Удалить", "Delete")).on_click(move |_, window, cx| {
                let path = delete_path.clone();
                let _ =
                    delete_entity.update(cx, |this, cx| this.delete_node(path, is_dir, window, cx));
            }),
        )
    }
}

fn panel_header(app: &mut MdPad, cx: &mut Context<MdPad>) -> AnyElement {
    let colors = Theme::global(cx).colors;
    let lang = app.lang();
    let regular = app.config().ui.regular();
    let glyphs = app.config().ui.glyph_icons;
    if let Some(vault) = app.vault() {
        let notes = vault.notes;
        let custom_title = app.option_text("sidebar", "title", "");
        let title = if custom_title.trim().is_empty() {
            vault.title()
        } else {
            custom_title
        };
        vault_header(&title, notes, regular, &colors, glyphs, lang, cx)
    } else {
        div()
            .h_full()
            .px(px(10.))
            .flex()
            .items_center()
            .text_size(px(regular))
            .font_weight(FontWeight::SEMIBOLD)
            .child(lang.t("Хранилище", "Vault"))
            .into_any_element()
    }
}

fn vault_header(
    title: &str,
    notes: usize,
    regular: f32,
    colors: &ThemeColor,
    glyphs: bool,
    lang: Lang,
    cx: &mut Context<MdPad>,
) -> AnyElement {
    let label = if notes > 0 {
        format!("{} · {notes}", title.to_uppercase())
    } else {
        title.to_uppercase()
    };
    let mut header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .h_full()
        .px(px(10.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(regular))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label),
        );
    header = header.child(
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                Button::new("vault-new-folder")
                    .ghost()
                    .small()
                    .tooltip(lang.t("Новая папка", "New folder"))
                    .child(if glyphs {
                        icons::glyph(Icon::FolderAdd, 16., colors.muted_foreground)
                    } else {
                        icons::icon(Icon::FolderAdd, 16., colors.muted_foreground)
                            .into_any_element()
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(root) = this.vault().map(|vault| vault.root.clone()) {
                            this.new_folder(root, window, cx);
                        }
                    })),
            )
            .child(
                Button::new("vault-refresh")
                    .ghost()
                    .small()
                    .tooltip(lang.t("Обновить список", "Refresh list"))
                    .child(if glyphs {
                        icons::glyph(Icon::Refresh, 16., colors.muted_foreground)
                    } else {
                        icons::icon(Icon::Refresh, 16., colors.muted_foreground).into_any_element()
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh_vault();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("vault-new")
                    .ghost()
                    .small()
                    .tooltip(lang.t("Новая заметка", "New note"))
                    .child(if glyphs {
                        icons::glyph(Icon::Add, 16., colors.muted_foreground)
                    } else {
                        icons::icon(Icon::Add, 16., colors.muted_foreground).into_any_element()
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(root) = this.vault().map(|vault| vault.root.clone()) {
                            this.new_note(root, window, cx);
                        }
                    })),
            ),
    );
    header.into_any_element()
}

fn dir_row(
    name: String,
    depth: usize,
    open: bool,
    path: PathBuf,
    regular: f32,
    radius: f32,
    glyphs: bool,
    colors: &ThemeColor,
    focused: bool,
    cx: &mut Context<MdPad>,
) -> AnyElement {
    let menu_path = path.clone();
    let menu_entity = cx.entity().downgrade();
    let drag_path = path.clone();
    let drag_name = name.clone();
    let drop_target = path.clone();
    let drop_colors = *colors;
    // Selection is an inversion (`select_bg` + `select_fg`), hover is the
    // accent surface. Neither is the muted surface any more: `muted` is a
    // panel tint, so on a monochrome theme a hovered row and a raised panel
    // were the same pixel, and the selected row kept its normal text colour.
    let tokens = Tokens::get(cx);
    let text = if focused {
        tokens.select_fg
    } else {
        colors.foreground
    };
    let glyph = if focused {
        tokens.select_fg
    } else {
        colors.muted_foreground
    };
    let row_h = (regular + 10.0).max(24.0);
    div()
        .id(format!("dir-{}", path.display()))
        .flex()
        .items_center()
        .w_full()
        .h(px(row_h))
        .min_w_0()
        .overflow_hidden()
        .pl(px(6. + depth as f32 * 16.))
        .pr(px(6.))
        .rounded(px(radius))
        .text_size(px(regular))
        .text_color(text)
        .gap_1()
        .when(focused, |row| {
            row.bg(tokens.select_bg)
                .border_l_2()
                .border_color(colors.primary)
        })
        .hover(|style| style.bg(colors.accent))
        .cursor_pointer()
        .child(if glyphs {
            icons::glyph(
                if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                14.,
                glyph,
            )
        } else {
            div()
                .flex_none()
                .child(icons::icon(
                    if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    14.,
                    glyph,
                ))
                .into_any_element()
        })
        // The name takes the leftover width and cuts itself with an ellipsis,
        // so a long folder cannot push the row past the panel edge (where it
        // used to be clipped) or shove the rename glyph out of the panel.
        .child(div().min_w_0().truncate().child(name))
        .on_drag(
            NodeDrag {
                path: drag_path,
                name: drag_name,
                is_dir: true,
            },
            |drag, _, _, cx| {
                cx.new(|_| NodeDragPreview {
                    name: drag.name.clone(),
                    is_dir: drag.is_dir,
                })
            },
        )
        .on_drop::<NodeDrag>(cx.listener(move |this, drag: &NodeDrag, window, cx| {
            this.move_node(drag.path.clone(), drop_target.clone(), window, cx);
        }))
        .drag_over::<NodeDrag>(move |style, _, _, _| {
            style
                .bg(drop_colors.accent)
                .border_1()
                .border_color(drop_colors.primary)
        })
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if event.click_count() >= 2 {
                this.begin_rename(path.clone(), true, window, cx);
            } else {
                this.toggle_expanded(path.clone());
            }
            cx.notify();
        }))
        .context_menu(node_menu(menu_path, true, menu_entity))
        .into_any_element()
}

fn note_row(
    name: &str,
    suffix: &str,
    depth: usize,
    selected: bool,
    focused: bool,
    path: &Path,
    regular: f32,
    small: f32,
    radius: f32,
    glyphs: bool,
    colors: &ThemeColor,
    cx: &mut Context<MdPad>,
) -> AnyElement {
    let path = path.to_path_buf();
    let menu_path = path.clone();
    let menu_entity = cx.entity().downgrade();
    let drag_path = path.clone();
    let drop_parent = path.parent().map(|parent| parent.to_path_buf());
    let drop_colors = *colors;
    let label = name.to_owned();
    let drag_label = label.clone();
    let suffix = suffix.to_owned();
    // Same state pair as a folder row: `select_bg`/`select_fg` for the open
    // note and the keyboard cursor, the accent surface for hover.
    let tokens = Tokens::get(cx);
    let marked = selected || focused;
    let text = if marked {
        tokens.select_fg
    } else {
        colors.foreground
    };
    let glyph = if marked {
        tokens.select_fg
    } else {
        colors.muted_foreground
    };

    let row_h = (regular + 10.0).max(24.0);
    div()
        .id(format!("note-{}", path.display()))
        .flex()
        .items_center()
        .gap_2()
        .w_full()
        .h(px(row_h))
        .min_w_0()
        .overflow_hidden()
        .gap_1()
        .pl(px(6. + depth as f32 * 16. + 14.))
        .pr(px(8.))
        .rounded(px(radius))
        .text_size(px(regular))
        .text_color(text)
        .when(marked, |row| row.bg(tokens.select_bg))
        .when(focused, |row| row.border_l_2().border_color(colors.primary))
        .hover(|style| style.bg(colors.accent))
        .cursor_pointer()
        .child(if glyphs {
            icons::glyph(Icon::Note, 14., glyph)
        } else {
            div()
                .flex_none()
                .child(icons::icon(Icon::Note, 14., glyph))
                .into_any_element()
        })
        // Long names end in an ellipsis instead of running under the panel
        // edge; `min_w_0` is what lets the label shrink below its text width.
        // `tests/ui_smoke.rs` asserts this element's bounds at 720×480.
        .child(
            div()
                .min_w_0()
                .truncate()
                .debug_selector(|| "sidebar-note-name".to_owned())
                .child(label),
        )
        .when(!suffix.is_empty(), |row| {
            row.child(
                div()
                    .flex_none()
                    .text_size(px(small))
                    .text_color(glyph)
                    .child(suffix),
            )
        })
        .on_drag(
            NodeDrag {
                path: drag_path,
                name: drag_label,
                is_dir: false,
            },
            |drag, _, _, cx| {
                cx.new(|_| NodeDragPreview {
                    name: drag.name.clone(),
                    is_dir: drag.is_dir,
                })
            },
        )
        .on_drop::<NodeDrag>(cx.listener(move |this, drag: &NodeDrag, window, cx| {
            if let Some(parent) = drop_parent.clone() {
                this.move_node(drag.path.clone(), parent, window, cx);
            }
        }))
        .drag_over::<NodeDrag>(move |style, _, _, _| {
            style
                .bg(drop_colors.accent)
                .border_1()
                .border_color(drop_colors.primary)
        })
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if event.click_count() >= 2 {
                this.begin_rename(path.clone(), false, window, cx);
            } else {
                this.open_note(path.clone(), window, cx);
                this.focus_editor(window, cx);
            }
        }))
        .context_menu(node_menu(menu_path, false, menu_entity))
        .into_any_element()
}

fn row_icon(icon: Icon, size: f32, color: Hsla, glyphs: bool) -> AnyElement {
    if glyphs {
        icons::glyph(icon, size, color)
    } else {
        div()
            .flex_none()
            .child(icons::icon(icon, size, color))
            .into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn rename_row(
    is_dir: bool,
    depth: usize,
    input: &Entity<InputState>,
    regular: f32,
    radius: f32,
    colors: &ThemeColor,
    glyphs: bool,
    focused: bool,
    cx: &mut Context<MdPad>,
) -> AnyElement {
    let tokens = Tokens::get(cx);
    let glyph = if focused {
        tokens.select_fg
    } else {
        colors.muted_foreground
    };
    let row_h = (regular + 10.0).max(24.0);
    div()
        .flex()
        .items_center()
        .w_full()
        .h(px(row_h))
        .min_w_0()
        .overflow_hidden()
        .gap_1()
        .pl(px(6. + depth as f32 * 16. + 14.))
        .pr(px(6.))
        .rounded(px(radius))
        .when(focused, |row| {
            row.bg(tokens.select_bg)
                .text_color(tokens.select_fg)
                .border_l_2()
                .border_color(colors.primary)
        })
        .child(row_icon(
            if is_dir { Icon::Folder } else { Icon::Note },
            14.,
            glyph,
            glyphs,
        ))
        // The field shares the row layout, so it takes the leftover width and
        // may shrink: without `min_w_0` a long name would widen the row past
        // the panel and push the OK/× buttons out of reach.
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(input).small().appearance(false).w_full()),
        )
        .child(
            Button::new("rename-ok")
                .ghost()
                .small()
                .label("OK")
                .on_click(cx.listener(|this, _, _, cx| this.commit_rename(cx))),
        )
        .child(
            Button::new("rename-cancel")
                .ghost()
                .small()
                .label("×")
                .on_click(cx.listener(|this, _, _, cx| this.cancel_rename(cx))),
        )
        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                this.cancel_rename(cx);
            }
        }))
        .into_any_element()
}
