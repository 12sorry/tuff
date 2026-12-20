use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::theme::{Theme, ThemeColor};
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app::MdPad;
use crate::config::{Config, LayoutConfig, UiConfig};
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::module::{SettingField, SettingKind};
use crate::theme::{ThemeKind, Tokens};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Editor,
    View,
    Plugins,
    Advanced,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Editor, Tab::View, Tab::Plugins, Tab::Advanced];

    fn key(self) -> &'static str {
        match self {
            Tab::Editor => "editor",
            Tab::View => "view",
            Tab::Plugins => "plugins",
            Tab::Advanced => "advanced",
        }
    }

    fn label(self, lang: Lang) -> &'static str {
        match self {
            Tab::Editor => lang.t("Редактор", "Editor"),
            Tab::View => lang.t("Вид", "Appearance"),
            Tab::Plugins => lang.t("Плагины", "Plugins"),
            Tab::Advanced => lang.t("Дополнительно", "Advanced"),
        }
    }

    fn hint(self, lang: Lang) -> &'static str {
        match self {
            Tab::Editor => lang.t(
                "Хранилище, шрифт документа, Vim и сохранение",
                "Vault, document font, Vim and saving",
            ),
            Tab::View => lang.t(
                "Язык, цветовая схема, темы и расположение панелей",
                "Language, color scheme, themes and panel layout",
            ),
            Tab::Plugins => lang.t("Внешние расширения редактора", "External editor extensions"),
            Tab::Advanced => lang.t(
                "Тонкая настройка интерфейса, модули и диагностика",
                "Fine-grained UI settings, modules and diagnostics",
            ),
        }
    }
}

struct CachedPlugin {
    id: String,
    name: String,
    description: String,
    permissions: Option<String>,
    abi_note: Option<String>,
}

pub struct Settings {
    focus: FocusHandle,
    mdpad: WeakEntity<MdPad>,
    kind: ThemeKind,
    modules: Vec<(&'static str, &'static str)>,
    enabled: Vec<String>,
    warnings: Vec<String>,
    schemas: Vec<(&'static str, &'static str, Vec<SettingField>)>,
    text_inputs: std::collections::HashMap<(&'static str, &'static str), Entity<InputState>>,
    options: std::collections::BTreeMap<String, std::collections::BTreeMap<String, toml::Value>>,
    vault: Option<String>,
    ui: UiConfig,
    layout: LayoutConfig,
    font_input: Entity<InputState>,
    mono_input: Entity<InputState>,
    live_preview: bool,
    live_reveal: crate::config::LiveReveal,
    vim: bool,
    autosave: bool,
    autosave_ms: u64,
    trash_delete: bool,
    tab: Tab,
    notice: Option<String>,
    cached_plugins: Vec<CachedPlugin>,
    cached_themes: Vec<crate::themes::Theme>,
    active_theme_id: Option<String>,
    active_preset_title: &'static str,
}

impl Settings {
    pub fn new(
        mdpad: WeakEntity<MdPad>,
        kind: ThemeKind,
        modules: crate::module::Registry,
        available_modules: Vec<(&'static str, &'static str)>,
        vault: Option<String>,
        options: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, toml::Value>,
        >,
        enabled: Vec<String>,
        warnings: Vec<String>,
        ui: UiConfig,
        layout: LayoutConfig,
        live_preview: bool,
        live_reveal: crate::config::LiveReveal,
        vim: bool,
        autosave: bool,
        autosave_ms: u64,
        trash_delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let font_input = cx.new(|cx| InputState::new(window, cx));
        font_input.update(cx, |state, cx| {
            state.set_value(ui.font_family.clone(), window, cx)
        });
        let mono_input = cx.new(|cx| InputState::new(window, cx));
        mono_input.update(cx, |state, cx| {
            state.set_value(ui.mono_font_family.clone(), window, cx)
        });

        let schemas = Self::collect_schemas(&modules);
        let mut text_inputs = std::collections::HashMap::new();
        Self::populate_text_inputs(&schemas, &options, &mut text_inputs, window, cx);

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let cached_plugins = Self::scan_plugins(ui.lang());
        let cached_themes = crate::themes::scan();
        let active_theme_id = crate::themes::active_id();
        let active_preset_title = crate::preset::active().title();
        Self {
            focus,
            mdpad,
            kind,
            modules: Self::merge_modules(&available_modules, &modules),
            enabled,
            warnings,
            schemas,
            text_inputs,
            options,
            vault,
            ui,
            layout,
            font_input,
            mono_input,
            live_preview,
            live_reveal,
            vim,
            autosave,
            autosave_ms,
            trash_delete,
            tab: Tab::Editor,
            notice: None,
            cached_plugins,
            cached_themes,
            active_theme_id,
            active_preset_title,
        }
    }

    fn populate_text_inputs(
        schemas: &[(&'static str, &'static str, Vec<SettingField>)],
        options: &std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, toml::Value>,
        >,
        text_inputs: &mut std::collections::HashMap<
            (&'static str, &'static str),
            Entity<InputState>,
        >,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (module, _, fields) in schemas {
            for field in fields {
                if let SettingKind::Text { default } = field.kind {
                    if text_inputs.contains_key(&(*module, field.key)) {
                        continue;
                    }
                    let value = options
                        .get(*module)
                        .and_then(|values| values.get(field.key))
                        .and_then(toml::Value::as_str)
                        .unwrap_or(default)
                        .to_owned();
                    let state = cx.new(|cx| InputState::new(window, cx));
                    state.update(cx, |state, cx| state.set_value(value, window, cx));
                    text_inputs.insert((*module, field.key), state);
                }
            }
        }
    }

    fn lang(&self) -> Lang {
        self.ui.lang()
    }

    fn set_language(&mut self, code: &'static str, cx: &mut Context<Self>) {
        if self.ui.language != code {
            self.ui.language = code.to_owned();
            self.refresh_plugins();
            self.apply(cx);
        }
    }

    fn scan_plugins(lang: Lang) -> Vec<CachedPlugin> {
        let dir = crate::plugin_manifest::plugins_dir();
        let mut entries: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_dir()
                    || matches!(
                        path.extension().and_then(|ext| ext.to_str()),
                        Some("wasm") | Some("wat")
                    )
            })
            .collect();
        entries.sort();

        let mut out = Vec::with_capacity(entries.len());
        for path in entries {
            let (stem, name, description, permissions, abi_note) =
                if path.is_dir() {
                    let stem = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "plugin".to_owned());
                    match crate::plugin_manifest::read_checked(&path) {
                        Ok(manifest) => {
                            let name = crate::plugin_manifest::display_name(&path);
                            let abi_note =
                                if crate::plugin_manifest::main_file(&path, manifest.as_ref())
                                    .is_none()
                                {
                                    Some(match manifest.as_ref().and_then(|m| m.main.as_deref()) {
                                        Some(main) => match lang {
                                            Lang::Ru => format!("не найден файл входа {main}"),
                                            Lang::En => format!("entry file not found: {main}"),
                                        },
                                        None => lang
                                            .t(
                                                "не найден файл плагина (.wasm/.wat)",
                                                "plugin file not found (.wasm/.wat)",
                                            )
                                            .to_owned(),
                                    })
                                } else {
                                    manifest
                                        .as_ref()
                                        .and_then(crate::plugin_manifest::abi_problem)
                                };
                            let permissions = manifest.as_ref().and_then(
                                crate::plugin_manifest::PluginManifest::permissions_summary,
                            );
                            let description = manifest
                                .and_then(|manifest| manifest.description)
                                .unwrap_or_else(|| {
                                    lang.t("пакет плагина", "plugin package").to_owned()
                                });
                            (stem, name, description, permissions, abi_note)
                        }
                        Err(err) => (
                            stem.clone(),
                            stem,
                            lang.t("пакет плагина", "plugin package").to_owned(),
                            None,
                            Some(err),
                        ),
                    }
                } else {
                    let stem = path
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "plugin".to_owned());
                    (
                        stem.clone(),
                        stem,
                        lang.t("одиночный .wasm/.wat", "single .wasm/.wat")
                            .to_owned(),
                        None,
                        None,
                    )
                };
            out.push(CachedPlugin {
                id: format!("wasm.{stem}"),
                name,
                description,
                permissions,
                abi_note,
            });
        }
        out
    }

    fn refresh_plugins(&mut self) {
        self.cached_plugins = Self::scan_plugins(self.lang());
    }

    fn refresh_themes(&mut self) {
        self.cached_themes = crate::themes::scan();
        self.active_theme_id = crate::themes::active_id();
        self.active_preset_title = crate::preset::active().title();
    }

    fn any_text_input_focused(&self, window: &Window, cx: &App) -> bool {
        if self.font_input.read(cx).focus_handle(cx).is_focused(window)
            || self.mono_input.read(cx).focus_handle(cx).is_focused(window)
        {
            return true;
        }
        self.text_inputs
            .values()
            .any(|state| state.read(cx).focus_handle(cx).is_focused(window))
    }

    fn collect_schemas(
        modules: &crate::module::Registry,
    ) -> Vec<(&'static str, &'static str, Vec<SettingField>)> {
        modules
            .iter()
            .filter_map(|module| {
                let fields = module.settings();
                if fields.is_empty() {
                    None
                } else {
                    Some((module.id(), module.title(), fields))
                }
            })
            .collect()
    }

    fn merge_modules(
        available: &[(&'static str, &'static str)],
        active: &crate::module::Registry,
    ) -> Vec<(&'static str, &'static str)> {
        let mut out = available.to_vec();
        for module in active.iter() {
            if !out.iter().any(|(id, _)| *id == module.id()) {
                out.push((module.id(), module.title()));
            }
        }
        out
    }

    fn module_enabled(&self, id: &str) -> bool {
        self.enabled.iter().any(|value| value == id)
    }

    fn set_module_enabled(
        &mut self,
        id: &str,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mdpad) = self.mdpad.upgrade() {
            mdpad.update(cx, |this, cx| this.set_module_enabled(id, enabled, cx));
            let snapshot = mdpad.read(cx);
            let active = snapshot.modules();
            self.modules = Self::merge_modules(snapshot.available_modules(), &active);
            self.schemas = Self::collect_schemas(&active);
            self.warnings = snapshot.warnings().to_vec();
            self.enabled = snapshot.config().modules.enabled.clone();
            Self::populate_text_inputs(
                &self.schemas,
                &self.options,
                &mut self.text_inputs,
                window,
                cx,
            );
        } else if enabled {
            if !self.enabled.iter().any(|value| value == id) {
                self.enabled.push(id.to_owned());
            }
        } else {
            self.enabled.retain(|value| value != id);
        }
    }

    fn toggle_module(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let enabled = !self.module_enabled(id);
        self.set_module_enabled(id, enabled, window, cx);
        cx.notify();
    }

    fn toggle_plugin(
        &mut self,
        id: String,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_module_enabled(&id, enabled, window, cx);
        let lang = self.lang();
        self.notice = Some(format!(
            "{}: {id}",
            if enabled {
                lang.t("Включён", "Enabled")
            } else {
                lang.t("Выключен", "Disabled")
            }
        ));
        cx.notify();
    }

    fn install_plugin_file(&mut self, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter("WASM plugin", &["wasm", "wat"])
            .set_title(self.lang().t("Установить плагин", "Install plugin"));
        cx.spawn(async move |this, cx| {
            let Some(source) = dialog.pick_file().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.finish_install(source.path().to_path_buf(), cx);
            });
        })
        .detach();
    }

    fn install_plugin_folder(&mut self, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new().set_title(
            self.lang()
                .t("Установить папку плагина", "Install plugin folder"),
        );
        cx.spawn(async move |this, cx| {
            let Some(source) = dialog.pick_folder().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.finish_install(source.path().to_path_buf(), cx);
            });
        })
        .detach();
    }

    fn pick_vault_folder(&mut self, cx: &mut Context<Self>) {
        let mut dialog =
            rfd::AsyncFileDialog::new().set_title(self.lang().t("Открыть папку", "Open folder"));
        if let Some(vault) = &self.vault {
            dialog = dialog.set_directory(vault);
        }
        cx.spawn(async move |this, cx| {
            let Some(folder) = dialog.pick_folder().await else {
                return;
            };
            let dir = folder.path().to_path_buf();
            let _ = this.update(cx, |this, cx| {
                if let Some(mdpad) = this.mdpad.upgrade() {
                    mdpad.update(cx, |app, cx| app.set_vault_root(dir, cx));
                    this.vault = mdpad
                        .read(cx)
                        .vault()
                        .map(|vault| vault.root.display().to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn finish_install(&mut self, source: std::path::PathBuf, cx: &mut Context<Self>) {
        let lang = self.lang();
        match crate::plugin_manifest::install(&source) {
            Ok(destination) => {
                self.refresh_plugins();
                let name = destination
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.notice = Some(match lang {
                    Lang::Ru => format!("Установлен {name}. Включите его ниже."),
                    Lang::En => format!("Installed {name}. Enable it below."),
                });
            }
            Err(error) => {
                self.notice = Some(match lang {
                    Lang::Ru => format!("Не удалось установить: {error}"),
                    Lang::En => format!("Failed to install: {error}"),
                });
            }
        }
        cx.notify();
    }

    fn plugins_tab(&self, colors: &ThemeColor, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang();
        let regular = self.ui.regular();
        let small = self.ui.small();

        let live_enabled = self
            .mdpad
            .upgrade()
            .map(|mdpad| mdpad.read(cx).config().modules.enabled.clone())
            .unwrap_or_else(|| self.enabled.clone());

        let mut column = div().flex().flex_col().gap_2().child(self.section(
            lang.t("ПЛАГИНЫ", "PLUGINS"),
            colors,
            cx,
        ));
        if self.cached_plugins.is_empty() {
            column = column.child(
                div()
                    .text_size(px(small))
                    .text_color(colors.muted_foreground)
                    .child(lang.t("Установленных плагинов нет.", "No plugins installed.")),
            );
        }
        for plugin in &self.cached_plugins {
            let id = plugin.id.clone();
            let on = live_enabled.iter().any(|value| value == &id);
            let row_id = id.clone();
            let mut info = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .truncate()
                        .text_size(px(regular))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(plugin.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(small))
                        .text_color(colors.muted_foreground)
                        .child(plugin.description.clone()),
                );
            if let Some(perms) = &plugin.permissions {
                info = info.child(
                    div()
                        .truncate()
                        .text_size(px(small))
                        .text_color(colors.muted_foreground)
                        .child(perms.clone()),
                );
            }
            if let Some(note) = &plugin.abi_note {
                info = info.child(
                    div()
                        .text_size(px(small))
                        .text_color(Tokens::get(cx).warn)
                        .child(note.clone()),
                );
            }
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .p(px(10.))
                    .rounded(px(self.ui.radius))
                    .border_1()
                    .border_color(colors.border)
                    .child(info)
                    .child(self.binary_toggle(
                        format!("plugin-{id}"),
                        on,
                        lang.t("Выкл", "Off"),
                        lang.t("Вкл", "On"),
                        cx.listener(move |this, _, window, cx| {
                            this.toggle_plugin(row_id.clone(), !on, window, cx)
                        }),
                        colors,
                    )),
            );
        }
        column = column.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .pt(px(4.))
                .child(
                    Button::new("plugin-install-file")
                        .small()
                        .label(lang.t("Установить файл…", "Install file…"))
                        .on_click(cx.listener(|this, _, _, cx| this.install_plugin_file(cx))),
                )
                .child(
                    Button::new("plugin-install-folder")
                        .small()
                        .label(lang.t("Установить папку…", "Install folder…"))
                        .on_click(cx.listener(|this, _, _, cx| this.install_plugin_folder(cx))),
                ),
        );
        let plugin_schemas: Vec<_> = self
            .schemas
            .iter()
            .filter(|(id, _, _)| id.starts_with("wasm."))
            .cloned()
            .collect();
        if !plugin_schemas.is_empty() {
            column = column.child(self.section(
                lang.t("ПАРАМЕТРЫ ПЛАГИНОВ", "PLUGIN SETTINGS"),
                colors,
                cx,
            ));
            for (module, title, fields) in plugin_schemas {
                column = column.child(
                    div()
                        .pt(px(4.))
                        .text_size(px(small))
                        .text_color(colors.muted_foreground)
                        .child(title),
                );
                for field in fields {
                    column = column.child(self.option_row(cx, module, &field));
                }
            }
        }
        if let Some(notice) = &self.notice {
            column = column.child(
                div()
                    .text_size(px(small))
                    .text_color(colors.muted_foreground)
                    .child(notice.clone()),
            );
        }
        column.into_any_element()
    }

    fn apply_text_option(
        &mut self,
        module: &'static str,
        key: &'static str,
        default: &'static str,
        cx: &mut Context<Self>,
    ) {
        let value = self
            .text_inputs
            .get(&(module, key))
            .map(|state| state.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let value = if value.is_empty() {
            default.to_owned()
        } else {
            value
        };
        self.store_option(module, key, toml::Value::String(value), cx);
    }

    fn opt_bool(&self, module: &str, key: &str, default: bool) -> bool {
        self.options
            .get(module)
            .and_then(|values| values.get(key))
            .and_then(toml::Value::as_bool)
            .unwrap_or(default)
    }

    fn opt_f32(&self, module: &str, key: &str, default: f32) -> f32 {
        self.options
            .get(module)
            .and_then(|values| values.get(key))
            .and_then(|value| {
                value
                    .as_float()
                    .or_else(|| value.as_integer().map(|v| v as f64))
            })
            .map(|value| value as f32)
            .unwrap_or(default)
    }

    fn store_option(
        &mut self,
        module: &'static str,
        key: &'static str,
        value: toml::Value,
        cx: &mut Context<Self>,
    ) {
        self.options
            .entry(module.to_owned())
            .or_default()
            .insert(key.to_owned(), value.clone());
        if let Some(mdpad) = self.mdpad.upgrade() {
            mdpad.update(cx, |this, cx| this.set_option(module, key, value, cx));
        }
        cx.notify();
    }

    fn toggle_option(
        &mut self,
        module: &'static str,
        key: &'static str,
        default: bool,
        cx: &mut Context<Self>,
    ) {
        let next = !self.opt_bool(module, key, default);
        self.store_option(module, key, toml::Value::Boolean(next), cx);
    }

    fn bump_option(
        &mut self,
        module: &'static str,
        key: &'static str,
        default: f32,
        min: f32,
        max: f32,
        step: f32,
        delta: f32,
        cx: &mut Context<Self>,
    ) {
        let current = self.opt_f32(module, key, default);
        let next = (current + delta * step).clamp(min, max);
        self.store_option(module, key, toml::Value::Float(next as f64), cx);
    }

    fn set_toolbar_position(&mut self, position: &'static str, cx: &mut Context<Self>) {
        if self.layout.toolbar_position != position {
            self.layout.toolbar_position = position.to_owned();
            self.apply(cx);
        }
    }

    fn set_status_position(&mut self, position: &'static str, cx: &mut Context<Self>) {
        if self.layout.status_position != position {
            self.layout.status_position = position.to_owned();
            self.apply(cx);
        }
    }

    fn set_content_align(&mut self, align: &'static str, cx: &mut Context<Self>) {
        if self.layout.content_align != align {
            self.layout.content_align = align.to_owned();
            self.apply(cx);
        }
    }

    fn set_side(&mut self, side: &'static str, cx: &mut Context<Self>) {
        if self.layout.sidebar_side != side {
            self.layout.sidebar_side = side.to_owned();
            self.apply(cx);
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if let Some(mdpad) = self.mdpad.upgrade() {
            let ui = self.ui.clone();
            let layout = self.layout.clone();
            mdpad.update(cx, |this, cx| this.apply_settings(ui, layout, cx));
        }
        cx.notify();
    }

    fn bump(&mut self, field: &str, delta: f32, cx: &mut Context<Self>) {
        match field {
            "font_size" => self.ui.font_size = (self.ui.font_size + delta).clamp(10., 24.),
            "small_size" => self.ui.small_size = (self.ui.small_size + delta).clamp(8., 20.),
            "mono_size" => self.ui.mono_font_size = (self.ui.mono_font_size + delta).clamp(9., 28.),
            "sidebar" => self
                .layout
                .set_sidebar_width(self.layout.sidebar_width + delta),
            "split" => {
                self.layout.split_ratio = (self.layout.split_ratio + delta).clamp(0.25, 0.75)
            }
            "preview" => {
                self.layout.preview_max_width =
                    (self.layout.preview_max_width + delta).clamp(320., 1200.)
            }
            "padding" => {
                self.layout.editor_padding = (self.layout.editor_padding + delta).clamp(0., 120.)
            }
            "radius" => self.ui.radius = (self.ui.radius + delta).clamp(0., 16.),
            "toolbar_height" => {
                self.ui.toolbar_height = (self.ui.toolbar_height + delta).clamp(28., 72.)
            }
            "status_height" => {
                self.ui.status_height = (self.ui.status_height + delta).clamp(24., 64.)
            }
            "transition" => self.ui.transition_ms = (self.ui.transition_ms + delta).clamp(0., 800.),
            "autosave_ms" => {
                let next = (self.autosave_ms as f32 + delta).clamp(500., 10_000.) as u64;
                self.autosave_ms = next;
                if let Some(mdpad) = self.mdpad.upgrade() {
                    mdpad.update(cx, |this, cx| this.set_autosave_ms(next, cx));
                }
                cx.notify();
                return;
            }
            _ => return,
        }
        self.apply(cx);
    }

    fn apply_ui_font(&mut self, cx: &mut Context<Self>) {
        let family = self.font_input.read(cx).value().trim().to_owned();
        self.ui.font_family = if family.is_empty() {
            crate::config::UiConfig::default().font_family
        } else {
            family
        };
        self.apply(cx);
    }

    fn apply_mono_font(&mut self, cx: &mut Context<Self>) {
        let family = self.mono_input.read(cx).value().trim().to_owned();
        self.ui.mono_font_family = if family.is_empty() {
            crate::config::UiConfig::default().mono_font_family
        } else {
            family
        };
        self.apply(cx);
    }

    fn set_theme(&mut self, kind: ThemeKind, cx: &mut Context<Self>) {
        self.kind = kind;
        if let Some(mdpad) = self.mdpad.upgrade() {
            mdpad.update(cx, |this, cx| this.set_theme(kind, cx));
        }
        cx.notify();
    }

    fn toggle_live_preview(&mut self, cx: &mut Context<Self>) {
        self.live_preview = !self.live_preview;
        let enabled = self.live_preview;
        if let Some(mdpad) = self.mdpad.upgrade() {
            mdpad.update(cx, |this, cx| this.set_live_preview(enabled, cx));
        }
        cx.notify();
    }

    fn set_live_reveal(&mut self, reveal: crate::config::LiveReveal, cx: &mut Context<Self>) {
        self.live_reveal = reveal;
        if let Some(mdpad) = self.mdpad.upgrade() {
            mdpad.update(cx, |this, cx| this.set_live_reveal(reveal, cx));
        }
        cx.notify();
    }

    fn toggle_vim(&mut self, cx: &mut Context<Self>) {
        self.vim = !self.vim;
        let vim = self.vim;
        if let Some(mdpad) = self.mdpad.upgrade() {
            mdpad.update(cx, |this, cx| this.set_vim(vim, cx));
        }
        cx.notify();
    }

    fn toggle_autosave(&mut self, cx: &mut Context<Self>) {
        self.autosave = !self.autosave;
        let autosave = self.autosave;
        if let Some(mdpad) = self.mdpad.upgrade() {
            mdpad.update(cx, |this, cx| this.set_autosave(autosave, cx));
        }
        cx.notify();
    }

    fn toggle_trash_delete(&mut self, cx: &mut Context<Self>) {
        self.trash_delete = !self.trash_delete;
        let trash = self.trash_delete;
        if let Some(mdpad) = self.mdpad.upgrade() {
            mdpad.update(cx, |this, cx| this.set_vault_delete(trash, cx));
        }
        cx.notify();
    }

    fn stepper(
        &self,
        cx: &mut Context<Self>,
        field: &'static str,
        label: &'static str,
        value: String,
        delta: f32,
    ) -> AnyElement {
        let lang = self.lang();
        let colors = Theme::global(cx).colors;
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(28.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(self.ui.regular()))
                    .child(label),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new(format!("{field}-minus"))
                            .ghost()
                            .small()
                            .compact()
                            .tooltip(lang.t("Меньше", "Decrease"))
                            .child(icons::icon(Icon::Remove, 14., colors.muted_foreground))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.bump(field, -delta, cx)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(56.))
                            .text_center()
                            .text_size(px(self.ui.small()))
                            .font_family(self.ui.mono_font_family.clone())
                            .child(value),
                    )
                    .child(
                        Button::new(format!("{field}-plus"))
                            .ghost()
                            .small()
                            .compact()
                            .tooltip(lang.t("Больше", "Increase"))
                            .child(icons::icon(Icon::Add, 14., colors.muted_foreground))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.bump(field, delta, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn font_row(
        &self,
        cx: &mut Context<Self>,
        label: &'static str,
        state: &Entity<InputState>,
        mono: bool,
    ) -> AnyElement {
        let lang = self.lang();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(120.))
                    .text_size(px(self.ui.regular()))
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(state).small().appearance(false)),
            )
            .child(
                Button::new(if mono { "mono-apply" } else { "ui-apply" })
                    .flex_none()
                    .ghost()
                    .small()
                    .label(lang.t("Применить", "Apply"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if mono {
                            this.apply_mono_font(cx)
                        } else {
                            this.apply_ui_font(cx)
                        }
                    })),
            )
            .into_any_element()
    }

    fn option_row(
        &self,
        cx: &mut Context<Self>,
        module: &'static str,
        field: &SettingField,
    ) -> AnyElement {
        let lang = self.lang();
        let key = field.key;
        let label = field.label_for(lang);
        let colors = Theme::global(cx).colors;
        let regular = self.ui.regular();
        let small = self.ui.small();

        match field.kind {
            SettingKind::Toggle { default } => {
                let on = self.opt_bool(module, key, default);
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(26.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(label),
                    )
                    .child(
                        Button::new(format!("{module}.{}", key))
                            .flex_none()
                            .label(if on {
                                lang.t("Вкл", "On")
                            } else {
                                lang.t("Выкл", "Off")
                            })
                            .small()
                            .when(on, |button| button.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_option(module, key, default, cx)
                            })),
                    )
                    .into_any_element()
            }
            SettingKind::Number {
                default,
                min,
                max,
                step,
            } => {
                let value = self.opt_f32(module, key, default);
                let text = if step >= 1.0 {
                    format!("{value:.0}")
                } else {
                    format!("{value:.1}")
                };
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(26.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new(format!("{module}.{}-minus", key))
                                    .ghost()
                                    .small()
                                    .compact()
                                    .tooltip(lang.t("Меньше", "Decrease"))
                                    .child(icons::icon(Icon::Remove, 14., colors.muted_foreground))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.bump_option(
                                            module, key, default, min, max, step, -1.0, cx,
                                        )
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(56.))
                                    .text_center()
                                    .text_size(px(small))
                                    .font_family(self.ui.mono_font_family.clone())
                                    .child(text),
                            )
                            .child(
                                Button::new(format!("{module}.{}-plus", key))
                                    .ghost()
                                    .small()
                                    .compact()
                                    .tooltip(lang.t("Больше", "Increase"))
                                    .child(icons::icon(Icon::Add, 14., colors.muted_foreground))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.bump_option(
                                            module, key, default, min, max, step, 1.0, cx,
                                        )
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            SettingKind::Text { default } => {
                let state = self.text_inputs.get(&(module, key)).cloned();
                match state {
                    Some(state) => div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(120.)).text_size(px(regular)).child(label))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&state).small().appearance(false)),
                        )
                        .child(
                            Button::new(format!("{module}.{key}-apply"))
                                .flex_none()
                                .ghost()
                                .small()
                                .label(lang.t("Применить", "Apply"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.apply_text_option(module, key, default, cx)
                                })),
                        )
                        .into_any_element(),
                    None => div()
                        .text_size(px(small))
                        .text_color(colors.muted_foreground)
                        .child(label)
                        .into_any_element(),
                }
            }
        }
    }

    fn binary_toggle(
        &self,
        id: String,
        on: bool,
        off_label: &'static str,
        on_label: &'static str,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        colors: &ThemeColor,
    ) -> AnyElement {
        let on_click = std::rc::Rc::new(on_click);
        let on_off = on_click.clone();
        let on_on = on_click;
        div()
            .flex_none()
            .flex()
            .items_center()
            .rounded(px(self.ui.radius))
            .border_1()
            .border_color(colors.border)
            .overflow_hidden()
            .child(
                Button::new(format!("{id}-off"))
                    .label(off_label)
                    .small()
                    .when(!on, |button| button.primary())
                    .on_click(move |ev, win, cx| {
                        if on {
                            on_off(ev, win, cx);
                        }
                    }),
            )
            .child(
                Button::new(format!("{id}-on"))
                    .label(on_label)
                    .small()
                    .when(on, |button| button.primary())
                    .on_click(move |ev, win, cx| {
                        if !on {
                            on_on(ev, win, cx);
                        }
                    }),
            )
            .into_any_element()
    }

    fn section(&self, title: &str, colors: &ThemeColor, _cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap_2()
            .pt(px(8.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px((self.ui.small() - 1.0).max(9.0)))
                    .font_family(self.ui.mono_font_family.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.muted_foreground)
                    .child(title.to_uppercase()),
            )
            .child(div().flex_1().min_w_0().h(px(1.)).bg(colors.border))
            .into_any_element()
    }
}

impl Settings {
    fn theme_button(&self, cx: &mut Context<Self>, kind: ThemeKind, label: &'static str) -> Button {
        let active = self.kind == kind;
        let id = match kind {
            ThemeKind::Light => "settings-theme-light",
            ThemeKind::Dark => "settings-theme-dark",
        };
        Button::new(id)
            .label(label)
            .small()
            .when(active, |button| button.primary())
            .on_click(cx.listener(move |this, _, _, cx| this.set_theme(kind, cx)))
    }

    fn nav(&self, colors: &ThemeColor, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang();
        let mut list = div().flex().flex_col().gap_1();
        for tab in Tab::ALL {
            let active = self.tab == tab;
            list = list.child(
                div()
                    .debug_selector(move || format!("settings-tab-{}", tab.key()))
                    .child(
                        Button::new(format!("settings-tab-{}", tab.key()))
                            .label(tab.label(lang))
                            .small()
                            .w_full()
                            .when(active, |button| button.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.tab != tab {
                                    this.notice = None;
                                    this.tab = tab;
                                    match tab {
                                        Tab::Plugins => this.refresh_plugins(),
                                        Tab::View | Tab::Advanced => this.refresh_themes(),
                                        Tab::Editor => {}
                                    }
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        div()
            .w(px(164.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .p(px(12.))
            .border_r_1()
            .border_color(colors.border)
            .bg(colors.border.opacity(0.06))
            .child(list)
            .into_any_element()
    }

    fn theme_row(
        &self,
        colors: &ThemeColor,
        cx: &mut Context<Self>,
        name: &str,
        description: &str,
        active: bool,
        id: Option<String>,
        key: String,
    ) -> AnyElement {
        let lang = self.lang();
        let action_id = id.clone();
        div()
            .debug_selector(|| "settings-theme-row".to_owned())
            .flex()
            .items_center()
            .gap_3()
            .p(px(10.))
            .rounded(px(self.ui.radius))
            .border_1()
            .border_color(if active {
                colors.primary
            } else {
                colors.border
            })
            .bg(colors.border.opacity(0.06))
            // The name/description column must be allowed to shrink below its
            // text's intrinsic width; otherwise the button is pushed past the
            // panel edge on a narrow window. `min_w_0` enables the shrink and
            // `truncate` ellipsizes the text instead of letting it overflow.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .debug_selector(|| "settings-theme-info".to_owned())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(self.ui.regular()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name.to_owned()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(self.ui.small()))
                            .text_color(colors.muted_foreground)
                            .child(description.to_owned()),
                    ),
            )
            .child(if active {
                Button::new(format!("theme-{key}-active"))
                    .label(lang.t("Активна", "Active"))
                    .small()
                    .flex_none()
                    .primary()
                    .into_any_element()
            } else {
                Button::new(format!("theme-{key}-use"))
                    .label(lang.t("Включить", "Activate"))
                    .small()
                    .flex_none()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_theme(action_id.clone(), window, cx)
                    }))
                    .into_any_element()
            })
            .into_any_element()
    }

    fn activate_theme(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        let result = match &id {
            Some(id) => crate::themes::set_active(Some(id)),
            None => crate::themes::set_active(None),
        };
        match result {
            Ok(()) => {
                self.notice = Some(match (&id, lang) {
                    (Some(id), Lang::Ru) => format!("Тема «{id}» включена."),
                    (Some(id), Lang::En) => format!("Theme \"{id}\" activated."),
                    (None, _) => lang
                        .t("Включена стандартная тема.", "Default theme activated.")
                        .to_owned(),
                });
                if let Some(mdpad) = self.mdpad.upgrade() {
                    mdpad.update(cx, |this, cx| this.reload_config(cx));
                }
                let config = Config::load();
                self.ui = config.ui;
                self.layout = config.layout;
                let font_family = self.ui.font_family.clone();
                let mono_family = self.ui.mono_font_family.clone();
                self.font_input
                    .update(cx, |state, cx| state.set_value(font_family, window, cx));
                self.mono_input
                    .update(cx, |state, cx| state.set_value(mono_family, window, cx));
                self.refresh_themes();
            }
            Err(error) => {
                self.notice = Some(match lang {
                    Lang::Ru => format!("Не удалось включить тему: {error}"),
                    Lang::En => format!("Failed to activate theme: {error}"),
                });
            }
        }
        cx.notify();
    }

    fn editor_tab(&self, colors: &ThemeColor, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang();
        let regular = self.ui.regular();
        let small = self.ui.small();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.section(lang.t("ХРАНИЛИЩЕ", "VAULT"), colors, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(small))
                            .font_family(self.ui.mono_font_family.clone())
                            .text_color(colors.muted_foreground)
                            .child(match &self.vault {
                                Some(path) => path.clone(),
                                None => lang
                                    .t("Папка заметок не выбрана", "No vault folder selected")
                                    .to_owned(),
                            }),
                    )
                    .child(
                        Button::new("settings-vault")
                            .small()
                            .flex_none()
                            .label(if self.vault.is_some() {
                                lang.t("Сменить папку…", "Change folder…")
                            } else {
                                lang.t("Выбрать папку…", "Choose folder…")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pick_vault_folder(cx);
                            })),
                    ),
            )
            .child(self.section(lang.t("ТЕКСТ", "TEXT"), colors, cx))
            .child(self.font_row(cx, lang.t("Шрифт", "Font"), &self.mono_input, true))
            .child(self.stepper(
                cx,
                "mono_size",
                lang.t("Размер текста", "Text size"),
                format!("{:.1}", self.ui.mono_font_size),
                0.5,
            ))
            .child(self.stepper(
                cx,
                "preview",
                lang.t("Ширина чтения", "Reading width"),
                format!("{:.0}", self.layout.preview_max_width),
                40.0,
            ))
            .child(self.stepper(
                cx,
                "padding",
                lang.t("Отступы редактора", "Editor padding"),
                format!("{:.0}", self.layout.editor_padding),
                8.0,
            ))
            .child(self.section(lang.t("ПОВЕДЕНИЕ", "BEHAVIOR"), colors, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child("Live Preview"),
                    )
                    .child(
                        div()
                            .debug_selector(|| "editor-live-preview".to_owned())
                            .child(self.binary_toggle(
                                "editor-live-preview".to_owned(),
                                self.live_preview,
                                lang.t("Выкл", "Off"),
                                lang.t("Вкл", "On"),
                                cx.listener(|this, _, _, cx| this.toggle_live_preview(cx)),
                                colors,
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(lang.t("Раскрытие разметки", "Syntax reveal")),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .debug_selector(|| "editor-reveal-span".to_owned())
                                    .child(
                                        Button::new("editor-reveal-span")
                                            .label(lang.t("Токен", "Span"))
                                            .small()
                                            .when(
                                                self.live_reveal == crate::config::LiveReveal::Span,
                                                |button| button.primary(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.set_live_reveal(
                                                    crate::config::LiveReveal::Span,
                                                    cx,
                                                )
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "editor-reveal-line".to_owned())
                                    .child(
                                        Button::new("editor-reveal-line")
                                            .label(lang.t("Строка", "Line"))
                                            .small()
                                            .when(
                                                self.live_reveal == crate::config::LiveReveal::Line,
                                                |button| button.primary(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.set_live_reveal(
                                                    crate::config::LiveReveal::Line,
                                                    cx,
                                                )
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "editor-reveal-raw".to_owned())
                                    .child(
                                        Button::new("editor-reveal-raw")
                                            .label("Raw")
                                            .small()
                                            .when(
                                                self.live_reveal == crate::config::LiveReveal::Raw,
                                                |button| button.primary(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.set_live_reveal(
                                                    crate::config::LiveReveal::Raw,
                                                    cx,
                                                )
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(lang.t("Vim-режим", "Vim mode")),
                    )
                    .child(self.binary_toggle(
                        "editor-vim".to_owned(),
                        self.vim,
                        lang.t("Выкл", "Off"),
                        lang.t("Вкл", "On"),
                        cx.listener(|this, _, _, cx| this.toggle_vim(cx)),
                        colors,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(lang.t("Автосохранение", "Autosave")),
                    )
                    .child(self.binary_toggle(
                        "editor-autosave".to_owned(),
                        self.autosave,
                        lang.t("Выкл", "Off"),
                        lang.t("Вкл", "On"),
                        cx.listener(|this, _, _, cx| this.toggle_autosave(cx)),
                        colors,
                    )),
            )
            .child(self.stepper(
                cx,
                "autosave_ms",
                lang.t("Интервал автосохранения, мс", "Autosave interval, ms"),
                format!("{}", self.autosave_ms),
                500.0,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(lang.t("Удаление файлов", "File deletion")),
                    )
                    .child(self.binary_toggle(
                        "vault-delete-mode".to_owned(),
                        self.trash_delete,
                        lang.t("Навсегда", "Permanent"),
                        lang.t("В корзину", "Trash"),
                        cx.listener(|this, _, _, cx| this.toggle_trash_delete(cx)),
                        colors,
                    )),
            )
            .into_any_element()
    }

    fn view_tab(&self, colors: &ThemeColor, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang();
        let regular = self.ui.regular();
        let active_id = &self.active_theme_id;
        let themes = &self.cached_themes;
        let mut list = div().flex().flex_col().gap_1();
        list = list.child(self.theme_row(
            colors,
            cx,
            lang.t("Стандартная", "Default"),
            lang.t(
                "Встроенное оформление по умолчанию.",
                "Built-in default appearance.",
            ),
            active_id.is_none(),
            None,
            "standard".to_owned(),
        ));
        for theme in themes {
            let active = active_id.as_deref() == Some(theme.id.as_str());
            list = list.child(self.theme_row(
                colors,
                cx,
                &theme.name,
                &theme.description,
                active,
                Some(theme.id.clone()),
                theme.id.clone(),
            ));
        }
        let mut column = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.section(lang.t("ЯЗЫК", "LANGUAGE"), colors, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .debug_selector(|| "settings-lang-ru".to_owned())
                            .child(
                                Button::new("settings-lang-ru")
                                    .label("Русский")
                                    .small()
                                    .when(lang == Lang::Ru, |button| button.primary())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.set_language("ru", cx)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(|| "settings-lang-en".to_owned())
                            .child(
                                Button::new("settings-lang-en")
                                    .label("English")
                                    .small()
                                    .when(lang == Lang::En, |button| button.primary())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.set_language("en", cx)),
                                    ),
                            ),
                    ),
            )
            .child(self.section(lang.t("ЦВЕТОВАЯ СХЕМА", "COLOR SCHEME"), colors, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(self.theme_button(cx, ThemeKind::Light, lang.t("Светлая", "Light")))
                    .child(self.theme_button(cx, ThemeKind::Dark, lang.t("Тёмная", "Dark"))),
            )
            .child(self.section(lang.t("ТЕМЫ ОФОРМЛЕНИЯ", "THEMES"), colors, cx))
            .child(list)
            .child(self.section(lang.t("КОМПОНОВКА", "LAYOUT"), colors, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(lang.t("Выравнивание контента", "Content alignment")),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("content-left")
                                    .label(lang.t("Слева", "Left"))
                                    .small()
                                    .when(self.layout.content_align == "left", |button| {
                                        button.primary()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_content_align("left", cx)
                                    })),
                            )
                            .child(
                                Button::new("content-center")
                                    .label(lang.t("По центру", "Center"))
                                    .small()
                                    .when(self.layout.content_align == "center", |button| {
                                        button.primary()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_content_align("center", cx)
                                    })),
                            )
                            .child(
                                Button::new("content-full")
                                    .label(lang.t("По ширине", "Full width"))
                                    .small()
                                    .when(self.layout.content_align == "full", |button| {
                                        button.primary()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_content_align("full", cx)
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(lang.t("Боковая панель", "Sidebar")),
                    )
                    .child(self.binary_toggle(
                        "side".to_owned(),
                        self.layout.sidebar_side == "right",
                        lang.t("Слева", "Left"),
                        lang.t("Справа", "Right"),
                        cx.listener(|this, _, _, cx| {
                            let next = if this.layout.sidebar_side == "right" {
                                "left"
                            } else {
                                "right"
                            };
                            this.set_side(next, cx);
                        }),
                        colors,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(lang.t("Панель инструментов", "Toolbar")),
                    )
                    .child(self.binary_toggle(
                        "toolbar-pos".to_owned(),
                        self.layout.toolbar_position == "bottom",
                        lang.t("Сверху", "Top"),
                        lang.t("Снизу", "Bottom"),
                        cx.listener(|this, _, _, cx| {
                            let next = if this.layout.toolbar_position == "bottom" {
                                "top"
                            } else {
                                "bottom"
                            };
                            this.set_toolbar_position(next, cx);
                        }),
                        colors,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(lang.t("Строка состояния", "Status bar")),
                    )
                    .child(self.binary_toggle(
                        "status-pos".to_owned(),
                        self.layout.status_position == "top",
                        lang.t("Снизу", "Bottom"),
                        lang.t("Сверху", "Top"),
                        cx.listener(|this, _, _, cx| {
                            let next = if this.layout.status_position == "top" {
                                "bottom"
                            } else {
                                "top"
                            };
                            this.set_status_position(next, cx);
                        }),
                        colors,
                    )),
            );
        if let Some(notice) = &self.notice {
            let tokens = Tokens::get(cx);
            let color = if notice.starts_with("Не удалось") || notice.starts_with("Failed")
            {
                tokens.error
            } else {
                colors.success
            };
            column = column.child(
                div()
                    .text_size(px(self.ui.small()))
                    .text_color(color)
                    .child(notice.clone()),
            );
        }
        column.into_any_element()
    }

    fn advanced_tab(&self, colors: &ThemeColor, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang();
        let regular = self.ui.regular();
        let small = self.ui.small();
        let dir = crate::themes::themes_dir();
        let mut column = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(self.section(lang.t("ИНТЕРФЕЙС", "INTERFACE"), colors, cx))
            .child(self.font_row(cx, lang.t("Шрифт UI", "UI font"), &self.font_input, false))
            .child(self.stepper(
                cx,
                "font_size",
                lang.t("Размер текста UI", "UI text size"),
                format!("{:.1}", self.ui.font_size),
                0.5,
            ))
            .child(self.stepper(
                cx,
                "small_size",
                lang.t("Мелкий текст", "Small text"),
                format!("{:.1}", self.ui.small_size),
                0.5,
            ))
            .child(self.stepper(
                cx,
                "radius",
                lang.t("Скругление", "Corner radius"),
                format!("{:.0}", self.ui.radius),
                1.0,
            ))
            .child(self.stepper(
                cx,
                "transition",
                lang.t("Анимация, мс", "Animation, ms"),
                format!("{:.0}", self.ui.transition_ms),
                20.0,
            ))
            .child(self.stepper(
                cx,
                "sidebar",
                lang.t("Ширина сайдбара", "Sidebar width"),
                format!("{:.0}", self.layout.sidebar_width),
                16.0,
            ))
            .child(self.stepper(
                cx,
                "split",
                lang.t("Доля редактора", "Editor split"),
                format!("{:.0}%", self.layout.split_ratio * 100.),
                0.02,
            ))
            .child(self.stepper(
                cx,
                "toolbar_height",
                lang.t("Высота тулбара", "Toolbar height"),
                format!("{:.0}", self.ui.toolbar_height),
                2.0,
            ))
            .child(self.stepper(
                cx,
                "status_height",
                lang.t("Высота статуса", "Status bar height"),
                format!("{:.0}", self.ui.status_height),
                2.0,
            ))
            .child(self.section(lang.t("МОДУЛИ", "MODULES"), colors, cx));
        for (id, title) in self.modules.clone() {
            if id.starts_with("wasm.") {
                continue;
            }
            let on = self.module_enabled(id);
            let row_h = (regular + 10.0).max(24.0);
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(row_h))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(regular))
                            .child(title),
                    )
                    .child(self.binary_toggle(
                        format!("module-{id}"),
                        on,
                        lang.t("Выкл", "Off"),
                        lang.t("Вкл", "On"),
                        cx.listener(move |this, _, window, cx| this.toggle_module(id, window, cx)),
                        colors,
                    )),
            );
        }
        let native_schemas: Vec<_> = self
            .schemas
            .iter()
            .filter(|(id, _, _)| !id.starts_with("wasm."))
            .cloned()
            .collect();
        if !native_schemas.is_empty() {
            column = column.child(self.section(
                lang.t("НАСТРОЙКИ МОДУЛЕЙ", "MODULE SETTINGS"),
                colors,
                cx,
            ));
            for (module, title, fields) in native_schemas {
                column = column.child(
                    div()
                        .pt(px(4.))
                        .text_size(px(small))
                        .text_color(colors.muted_foreground)
                        .child(title),
                );
                for field in fields {
                    column = column.child(self.option_row(cx, module, &field));
                }
            }
        }
        if !self.warnings.is_empty() {
            column = column.child(self.section(lang.t("ДИАГНОСТИКА", "DIAGNOSTICS"), colors, cx));
            for warning in &self.warnings {
                column = column.child(
                    div()
                        .text_size(px(small))
                        .text_color(colors.primary)
                        .child(format!("⚠ {warning}")),
                );
            }
        }
        column = column
            .child(self.section(lang.t("ОБСЛУЖИВАНИЕ", "MAINTENANCE"), colors, cx))
            .child(
                div()
                    .debug_selector(|| "settings-folder-row".to_owned())
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .debug_selector(|| "settings-folder-path".to_owned())
                            .text_size(px(small))
                            .font_family(self.ui.mono_font_family.clone())
                            .text_color(colors.muted_foreground)
                            .child(dir.to_string_lossy().into_owned()),
                    )
                    .child(
                        Button::new("themes-open")
                            .small()
                            .flex_none()
                            .label(lang.t("Папка тем", "Themes folder"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let dir = crate::themes::themes_dir();
                                if let Err(error) =
                                    std::process::Command::new("xdg-open").arg(&dir).spawn()
                                {
                                    this.notice = Some(match this.lang() {
                                        Lang::Ru => {
                                            format!("Не удалось открыть {}: {error}", dir.display())
                                        }
                                        Lang::En => {
                                            format!("Failed to open {}: {error}", dir.display())
                                        }
                                    });
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("themes-refresh")
                            .small()
                            .flex_none()
                            .label(lang.t("Обновить", "Refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_themes();
                                this.refresh_plugins();
                                this.notice = Some(
                                    this.lang()
                                        .t(
                                            "Списки тем и плагинов обновлены.",
                                            "Theme and plugin lists refreshed.",
                                        )
                                        .to_owned(),
                                );
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .pt(px(4.))
                    .child(
                        Button::new("config-open")
                            .small()
                            .label(lang.t("Папка конфигурации", "Config folder"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let dir = crate::config::config_dir();
                                if let Err(error) =
                                    std::process::Command::new("xdg-open").arg(&dir).spawn()
                                {
                                    this.notice = Some(match this.lang() {
                                        Lang::Ru => {
                                            format!("Не удалось открыть {}: {error}", dir.display())
                                        }
                                        Lang::En => {
                                            format!("Failed to open {}: {error}", dir.display())
                                        }
                                    });
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("plugin-folder")
                            .small()
                            .label(lang.t("Папка плагинов", "Plugins folder"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let dir = crate::plugin_manifest::plugins_dir();
                                if let Err(error) =
                                    std::process::Command::new("xdg-open").arg(&dir).spawn()
                                {
                                    this.notice = Some(match this.lang() {
                                        Lang::Ru => {
                                            format!("Не удалось открыть {}: {error}", dir.display())
                                        }
                                        Lang::En => {
                                            format!("Failed to open {}: {error}", dir.display())
                                        }
                                    });
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .pt(px(6.))
                    .text_size(px(small))
                    .font_family(self.ui.mono_font_family.clone())
                    .text_color(colors.muted_foreground)
                    .child(format!("tuff {}", env!("CARGO_PKG_VERSION"))),
            );
        if let Some(notice) = &self.notice {
            column = column.child(
                div()
                    .text_size(px(small))
                    .text_color(colors.muted_foreground)
                    .child(notice.clone()),
            );
        }
        column.into_any_element()
    }
}

impl Render for Settings {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang();
        let colors = Theme::global(cx).colors;
        let regular = self.ui.regular();
        let small = self.ui.small();

        let content = match self.tab {
            Tab::Editor => self.editor_tab(&colors, cx),
            Tab::View => self.view_tab(&colors, cx),
            Tab::Plugins => self.plugins_tab(&colors, cx),
            Tab::Advanced => self.advanced_tab(&colors, cx),
        };

        let warning_badge = if self.warnings.is_empty() {
            None
        } else {
            Some(
                div()
                    .text_size(px(small))
                    .text_color(colors.primary)
                    .child(format!("⚠ {}", self.warnings.len())),
            )
        };

        div()
            .id("settings-root")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && !event.keystroke.modifiers.modified()
                    && !this.any_text_input_focused(window, cx)
                {
                    window.remove_window();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .text_color(colors.foreground)
            .text_size(px(regular))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(18.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(colors.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(|| "settings-header-title".to_owned())
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(regular + 4.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(lang.t("Настройки", "Settings")),
                            )
                            .child(
                                div()
                                    .text_size(px(small))
                                    .text_color(colors.muted_foreground)
                                    .truncate()
                                    .child(self.tab.hint(lang)),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(|| "settings-header-actions".to_owned())
                            .flex()
                            .items_center()
                            .gap_2()
                            .children(warning_badge)
                            .child(
                                Button::new("settings-close")
                                    .label(lang.t("Закрыть", "Close"))
                                    .small()
                                    .on_click(|_, window, _| window.remove_window()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.nav(&colors, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .min_h_0()
                            .id("settings-content")
                            .debug_selector(|| "settings-content".to_owned())
                            .overflow_y_scroll()
                            .p(px(18.))
                            .child(content),
                    ),
            )
    }
}
